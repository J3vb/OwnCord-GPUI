//! How a stream goes, read while the screen shows it.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::time::Duration;

use futures_util::FutureExt;
use owncord_voice_api::{StreamInfo, StreamLimit, VideoKind, VideoSource};
use tokio::time::Instant;

use super::super::video::Own;
use super::publish_video::budget;
use super::{Call, Done, EngineTask, Media};
use crate::room::{Allowed, BoxFuture, StreamCounters, StreamMeter};
use crate::screen::{Held, bitrate};

/// Between two readings of a stream.
pub(crate) const READ_EVERY: Duration = Duration::from_secs(1);

/// The streams that are read.
#[derive(Default)]
pub(super) struct StreamInfos(HashMap<VideoSource, Reading>);

struct Reading {
    meter: StreamMeter,
    /// The next one; `None` while one runs.
    due: Option<Instant>,
}

impl StreamInfos {
    /// When the next reading is due.
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.0.values().filter_map(|r| r.due).min()
    }
}

impl Call {
    /// Which of this client's own videos `source` is.
    fn own_source(&self, source: VideoSource) -> Option<Own> {
        (source.user == self.video.me).then_some(match source.kind {
            VideoKind::Screen => Own::Screen,
            _ => Own::Camera,
        })
    }

    /// Reads `source` in the live room, when it is there.
    fn read_stream(&self, source: VideoSource) -> Option<BoxFuture<Option<StreamCounters>>> {
        match self.own_source(source) {
            Some(own) => self.own_video_counters(own),
            None => match &self.media {
                Media::Live { room, .. } => room.video_counters(source),
                _ => None,
            },
        }
    }

    /// What this client's shared screen may be; `None` for another `source`.
    fn allowed(&self, source: VideoSource) -> Option<Allowed> {
        let spec = match self.own_source(source)? {
            Own::Screen => self.own_video_spec(Own::Screen)?,
            Own::Camera => return None,
        };
        let budget = budget(self.video.rules.cap, Own::Screen, self.camera.on);
        let chosen = bitrate(self.screen.share.as_ref()?);
        Some(Allowed {
            fps: spec.fps,
            bitrate: spec.bitrate,
            server: (budget != 0 && budget < chosen).then_some(self.video.rules.cap),
        })
    }
}

impl EngineTask {
    /// Reads the streams whose [`StreamInfo`] the screen shows, each at most
    /// once in [`READ_EVERY`].
    pub(super) fn read_streams(&mut self) {
        let Some(call) = &self.call else {
            self.infos.0.clear();
            return;
        };
        let now = Instant::now();
        let wanted = self.video.infos_wanted(call.owner.session_id);
        // One that shows again within the time waits as before.
        (self.infos.0).retain(|s, r| wanted.contains(s) || r.due.is_none_or(|at| at > now));
        for source in wanted {
            let reading = self.infos.0.entry(source).or_insert_with(|| Reading {
                meter: StreamMeter::new(now),
                due: Some(now),
            });
            if reading.due.is_none_or(|at| at > now) {
                continue;
            }
            let (Some(read), Media::Live { id, stats, .. }) =
                (call.read_stream(source), &call.media)
            else {
                reading.due = Some(now + READ_EVERY);
                self.video
                    .tell_info(call.owner.session_id, source, StreamInfo::default());
                continue;
            };
            reading.due = None;
            let (id, stop) = (*id, stats.stop.token().clone());
            self.work.spawn(async move {
                let counters = tokio::select! {
                    c = AssertUnwindSafe(read).catch_unwind() => c.unwrap_or(None),
                    () = stop.cancelled() => None,
                };
                Done::StreamRead {
                    id,
                    source,
                    counters,
                }
            });
        }
    }

    /// A reading of `source` in room `id` ended.
    pub(super) fn stream_read(
        &mut self,
        id: u64,
        source: VideoSource,
        counters: Option<StreamCounters>,
    ) {
        let Some(reading) = self.infos.0.get_mut(&source) else {
            return;
        };
        let now = Instant::now();
        reading.due = Some(now + READ_EVERY);
        let Some(call) = &self.call else {
            return;
        };
        if !matches!(call.media, Media::Live { id: live, .. } if live == id) {
            return;
        }
        let own_screen = call.own_source(source) == Some(Own::Screen);
        let mut info = counters.map_or_else(StreamInfo::default, |mut counters| {
            counters.captured = self.screen.given().filter(|_| own_screen);
            reading.meter.next(counters, call.allowed(source), now)
        });
        if own_screen {
            let server = call.allowed(source).and_then(|a| a.server);
            info.limit = match self.screen.held() {
                _ if call.screen.unwatched() => Some(StreamLimit::Unwatched),
                None => info.limit,
                Some(Held::Card) => Some(StreamLimit::Computer),
                Some(Held::Upload) => Some(StreamLimit::Upload),
                Some(Held::Limit) => server.map(StreamLimit::Server).or(info.limit),
            };
        }
        self.video.tell_info(call.owner.session_id, source, info);
    }
}
