//! The statistics of the live room: read every [`STATS_EVERY`] and sent to
//! the client.

use std::panic::AssertUnwindSafe;
use std::time::Duration;

use futures_util::FutureExt;
use owncord_voice_api::VoiceOutputKind;
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, DropGuard};

use super::{Call, Done, EngineTask, Media};
use crate::room::{RoomCounters, StatsMeter};

/// The statistics of a live room.
pub(super) struct LiveStats {
    pub(super) meter: StatsMeter,
    /// The next reading; `None` while one runs.
    pub(super) due: Option<Instant>,
    /// Ends a running reading with the room.
    pub(super) stop: DropGuard,
}

impl LiveStats {
    pub(super) fn new(stop: &CancellationToken) -> Self {
        let now = Instant::now();
        Self {
            meter: StatsMeter::new(now),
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
        let Some(counters) = room.counters() else {
            return;
        };
        let id = *id;
        let stop = stats.stop.token().clone();
        self.work.spawn(async move {
            let counters = tokio::select! {
                c = AssertUnwindSafe(counters).catch_unwind() => c.unwrap_or(None),
                () = stop.cancelled() => None,
            };
            let counters = counters.map(Box::new);
            Done::Counted { id, counters }
        });
    }

    /// A reading ended: the statistics go out, and the next one is planned.
    pub(super) async fn counted(&mut self, id: u64, counters: Option<Box<RoomCounters>>) {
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
        if let Some(counters) = counters {
            audio
                .unheard
                .arrived(counters.inbound.values().map(|p| p.arrived).sum());
            let stats = stats.meter.next(*counters, now);
            self.emit(owner, VoiceOutputKind::Stats(stats)).await;
        }
    }
}
