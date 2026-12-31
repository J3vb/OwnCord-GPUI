//! The statistics of the live room: read every [`STATS_EVERY`] and sent to
//! the client.

use std::panic::AssertUnwindSafe;
use std::time::Duration;

use futures_util::FutureExt;
use owncord_voice_api::VoiceOutputKind;
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, DropGuard};

use super::super::camera_flow::CameraWatch;
use super::super::video::Own;
use super::{Call, Done, EngineTask, Media};
use crate::room::{RoomCounters, StatsMeter, StreamCounters};

/// The statistics of a live room.
pub(super) struct LiveStats {
    pub(super) meter: StatsMeter,
    pub(super) camera: CameraWatch,
    /// How often the microphone was opened up to the last reading.
    mic_opens: u64,
    /// The next reading; `None` while one runs.
    pub(super) due: Option<Instant>,
    /// Ends a running reading with the room.
    pub(super) stop: DropGuard,
}

impl LiveStats {
    /// `mic_opens`: how often the microphone was opened so far.
    pub(super) fn new(mic_opens: u64, stop: &CancellationToken) -> Self {
        let now = Instant::now();
        Self {
            meter: StatsMeter::new(now),
            camera: CameraWatch::new(now),
            mic_opens,
            due: Some(now + STATS_EVERY),
            stop: stop.child_token().drop_guard(),
        }
    }
}

/// How often the call's statistics are read and sent.
pub(crate) const STATS_EVERY: Duration = Duration::from_secs(2);

impl EngineTask {
    /// Starts reading the live room's counters when that is due.
    pub(super) fn count_if_due(&mut self) {
        let camera = (self.call.as_ref())
            .filter(|call| call.secured && call.camera.on)
            .and_then(|call| call.own_video_counters(Own::Camera));
        let Some(Call {
            media: Media::Live {
                id, room, stats, ..
            },
            ..
        }) = self.call.as_mut()
        else {
            return;
        };
        if stats.due.is_none_or(|at| at > Instant::now()) {
            return;
        }
        stats.due = None;
        if camera.is_none() {
            stats.camera.off(Instant::now());
        }
        let Some(counters) = room.counters() else {
            return;
        };
        let id = *id;
        let stop = stats.stop.token().clone();
        self.work.spawn(async move {
            let camera = async {
                match camera {
                    Some(camera) => camera.await,
                    None => None,
                }
            };
            let both = async { tokio::join!(counters, camera) };
            let (counters, camera) = tokio::select! {
                c = AssertUnwindSafe(both).catch_unwind() => c.unwrap_or((None, None)),
                () = stop.cancelled() => (None, None),
            };
            let counters = counters.map(Box::new);
            Done::Counted {
                id,
                counters,
                camera,
            }
        });
    }

    /// A reading ended: the statistics go out, and the next one is planned.
    pub(super) async fn counted(
        &mut self,
        id: u64,
        counters: Option<Box<RoomCounters>>,
        camera: Option<StreamCounters>,
    ) {
        let Some(Call {
            owner,
            media:
                Media::Live {
                    id: live,
                    stats,
                    audio,
                    ..
                },
            ..
        }) = self.call.as_mut()
        else {
            return;
        };
        if *live != id {
            return;
        }
        let now = Instant::now();
        stats.due = Some(now + STATS_EVERY);
        let owner = *owner;
        let flows = stats.camera.next(camera, now);
        if let Some(counters) = counters {
            audio
                .unheard
                .arrived(counters.inbound.values().map(|p| p.arrived).sum());
            let opens = self.audio.mic_opens();
            if std::mem::replace(&mut stats.mic_opens, opens) != opens {
                stats.meter.paused();
            }
            let stats = stats.meter.next(*counters, now);
            self.emit(owner, VoiceOutputKind::Stats(stats)).await;
        }
        for flow in flows {
            tracing::info!(target: "owncord_voice", ?flow, "the camera's pictures");
            self.emit(owner, VoiceOutputKind::CameraFlow(flow)).await;
        }
    }
}
