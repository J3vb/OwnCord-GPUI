//! This client's own videos in a room: each is published while it is wanted,
//! changed in place where that works, and withdrawn or replaced elsewhere. The camera and the
//! shared screen decide what they want (`camera.rs`, `share_screen.rs`).

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use futures_util::FutureExt;
use owncord_proto::UserId;
use owncord_voice_api::{VideoFormat, VideoRules};
use tokio::time::Instant;
use tokio_util::sync::DropGuard;

use super::super::video::Own;
use super::super::video_format::{FormatPick, Viewers};
use super::{Call, Done, EngineTask, MAX_PUBLISH_TRIES, Media, retry_delay};
use crate::outlets::PictureSink;
use crate::room::{BoxFuture, LocalVideo, Maker, PublishFailed, StreamCounters, VideoSpec};
use crate::video::Encoders;

const BOTH: [Own; 2] = [Own::Camera, Own::Screen];

/// Between a publication that went and the next one of the same video. The
/// media server tells the others of a new one at once and of the end of the old
/// one up to a quarter of a second later, and the current client then clears
/// the new picture with the old (G-653).
const REST: Duration = Duration::from_millis(500);

/// What both videos of one call go by.
pub(super) struct CallVideo {
    pub(super) me: UserId,
    /// What the server says of video.
    pub(super) rules: VideoRules,
    pub(super) viewers: Viewers,
    pub(super) encoders: Encoders,
}

impl CallVideo {
    pub(super) fn new(me: UserId, encoders: Encoders) -> Self {
        Self {
            me,
            rules: VideoRules::default(),
            viewers: Viewers::new(me),
            encoders,
        }
    }

    /// The format to send in now, and who makes it. `ready`: it can come
    /// ready-made, which is best.
    pub(super) fn format(
        &self,
        pick: &mut FormatPick,
        chosen: Option<VideoFormat>,
        ready: bool,
        now: Instant,
    ) -> (VideoFormat, Maker) {
        let ready = ready && chosen.is_none_or(|format| format == VideoFormat::H264);
        let preferred = if ready {
            VideoFormat::H264
        } else {
            preferred(chosen, self.encoders)
        };
        let format = pick.pick(preferred, self.viewers.show(preferred), now);
        let maker = match format {
            VideoFormat::H264 if ready => Maker::Ready,
            VideoFormat::H264 if self.encoders.h264_hardware => Maker::Hardware,
            _ => Maker::Software,
        };
        (format, maker)
    }
}

/// The format to send in when everybody shows it. Left to the engine, that
/// is H.264 where the graphics card makes it (on Windows, as the current
/// client), and VP8 elsewhere: in software it costs the least.
fn preferred(chosen: Option<VideoFormat>, encoders: Encoders) -> VideoFormat {
    match chosen {
        Some(format) if encoders.has(format) => format,
        None if cfg!(windows) && encoders.h264_hardware => VideoFormat::H264,
        _ => VideoFormat::Vp8,
    }
}

/// A camera beside a shared screen gets at least this much of the server's
/// limit, in bit/s: below it a 360p picture turns to mush.
const CAMERA_FLOOR: u64 = 300_000;

/// What each video may send under the server's limit `cap`; `0` is no limit.
/// One alone gets all of it, and beside a shared screen the camera gets a
/// quarter (the current client's `videoBudget.ts`).
pub(super) fn budget(cap: u64, which: Own, both: bool) -> u64 {
    if cap == 0 || !both {
        return cap;
    }
    let camera = (cap / 4).max(CAMERA_FLOOR).min(cap.div_ceil(2));
    match which {
        Own::Camera => camera,
        Own::Screen => (cap - camera).max(1),
    }
}

/// `rate` held under `budget`.
pub(super) fn budgeted(rate: u64, budget: u64) -> u64 {
    if budget == 0 { rate } else { rate.min(budget) }
}

/// This client's own videos in one live room.
#[derive(Default)]
pub(super) struct RoomVideos {
    camera: RoomVideo,
    screen: RoomVideo,
}

impl RoomVideos {
    fn of(&self, which: Own) -> &RoomVideo {
        match which {
            Own::Camera => &self.camera,
            Own::Screen => &self.screen,
        }
    }

    fn of_mut(&mut self, which: Own) -> &mut RoomVideo {
        match which {
            Own::Camera => &mut self.camera,
            Own::Screen => &mut self.screen,
        }
    }
}

#[derive(Default)]
struct RoomVideo {
    publication: Publication,
    /// Publishes that failed in a row.
    tries: u32,
}

#[derive(Default)]
enum Publication {
    #[default]
    None,
    /// Being published; dropping the guard gives it up.
    Publishing {
        spec: VideoSpec,
        /// It went off meanwhile, or the right to send it: what comes of it
        /// is withdrawn, also when it is on again by then.
        stale: bool,
        _cancel: DropGuard,
    },
    Live {
        spec: VideoSpec,
        video: Box<dyn LocalVideo>,
    },
    Withdrawing,
    /// One has just gone: the next one at this time ([`REST`]).
    Rest(Instant),
    /// It failed: again at this time.
    Waiting(Instant),
}

impl Call {
    /// When one of this client's videos is to be published again.
    pub(super) fn own_video_deadline(&self) -> Option<Instant> {
        let Media::Live { own, .. } = &self.media else {
            return None;
        };
        let due = BOTH
            .into_iter()
            .filter_map(|which| match own.of(which).publication {
                Publication::Waiting(at) | Publication::Rest(at) => Some(at),
                _ => None,
            });
        due.min()
    }

    /// Where the pictures of a video go: its publication, once it has one.
    pub(super) fn own_video(&self, which: Own) -> Option<Arc<dyn PictureSink>> {
        match &self.media {
            Media::Live { own, .. } => match &own.of(which).publication {
                Publication::Live { video, .. } => Some(video.sink()),
                _ => None,
            },
            _ => None,
        }
    }

    /// What a video is published with.
    pub(super) fn own_video_spec(&self, which: Own) -> Option<&VideoSpec> {
        match &self.media {
            Media::Live { own, .. } => match &own.of(which).publication {
                Publication::Live { spec, .. } => Some(spec),
                _ => None,
            },
            _ => None,
        }
    }

    /// Reads how a video goes, once it is published.
    pub(super) fn own_video_counters(
        &self,
        which: Own,
    ) -> Option<BoxFuture<Option<StreamCounters>>> {
        match &self.media {
            Media::Live { own, .. } => match &own.of(which).publication {
                Publication::Live { video, .. } => Some(video.counters()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether publishing failed too often. The next time counts from zero.
    pub(super) fn gave_up_sending(&mut self, which: Own) -> bool {
        let gave_up = matches!(&self.media, Media::Live { own, .. }
            if own.of(which).tries >= MAX_PUBLISH_TRIES);
        if gave_up {
            self.forget_tries(which);
        }
        gave_up
    }

    pub(super) fn forget_tries(&mut self, which: Own) {
        if let Media::Live { own, .. } = &mut self.media {
            own.of_mut(which).tries = 0;
        }
    }
}

impl EngineTask {
    /// Publishes a video in the live room, withdraws it when it is not `on`,
    /// or makes what is published fit `spec`. Without a `spec`
    /// (its pictures are to come) what is published stays, for the next ones.
    pub(super) fn publish_video(
        &mut self,
        which: Own,
        on: bool,
        spec: Option<VideoSpec>,
        now: Instant,
    ) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let secured = call.secured;
        let Media::Live {
            id,
            room,
            own,
            restoring,
            ..
        } = &mut call.media
        else {
            return;
        };
        let id = *id;
        let own = own.of_mut(which);
        match &mut own.publication {
            Publication::Publishing { stale, .. } => *stale |= !on,
            Publication::Live { spec: sent, .. } if !on || spec.is_some_and(|s| !sent.fits(&s)) => {
                return self.withdraw_video(id, which);
            }
            Publication::Live { spec: sent, video } => {
                // One that failed is tried again at the next step.
                if let Some(spec) = spec.map(|s| s.settled(sent)).filter(|s| s != sent)
                    && video.follow(&spec)
                {
                    *sent = spec;
                }
            }
            Publication::Rest(at) if *at <= now => own.publication = Publication::None,
            Publication::Waiting(at) if !on || *at <= now => {
                own.publication = Publication::None;
            }
            _ => {}
        }
        if on
            && let Some(spec) = spec
            && secured
            && restoring.is_none()
            && matches!(own.publication, Publication::None)
            && let Some(publish) = room.publish_video(spec)
        {
            let cancel = self.stop.child_token();
            own.publication = Publication::Publishing {
                spec,
                stale: false,
                _cancel: cancel.clone().drop_guard(),
            };
            self.work.spawn(async move {
                let result = tokio::select! {
                    r = AssertUnwindSafe(publish).catch_unwind() => r.unwrap_or(Err(PublishFailed)),
                    () = cancel.cancelled() => Err(PublishFailed),
                };
                Done::VideoPublished { id, which, result }
            });
        }
    }

    fn room_video(&mut self, id: u64, which: Own) -> Option<&mut RoomVideo> {
        match self.call.as_mut().map(|c| &mut c.media) {
            Some(Media::Live { id: live, own, .. }) if *live == id => Some(own.of_mut(which)),
            _ => None,
        }
    }

    /// A publish of a video in room `id` ended. The send slot is set on the
    /// room again, as for the microphone.
    pub(super) fn video_published(
        &mut self,
        id: u64,
        which: Own,
        result: Result<Box<dyn LocalVideo>, PublishFailed>,
    ) {
        let Some(own) = self.room_video(id, which) else {
            return;
        };
        let Publication::Publishing { spec, stale, .. } = &own.publication else {
            return;
        };
        let (spec, stale) = (*spec, *stale);
        match result {
            Ok(video) => {
                own.tries = 0;
                own.publication = Publication::Live { spec, video };
                if let Some(Call {
                    send,
                    media: Media::Live { room, .. },
                    ..
                }) = &self.call
                {
                    room.send_with(*send);
                }
                if stale {
                    self.withdraw_video(id, which);
                }
            }
            Err(PublishFailed) => {
                own.tries += 1;
                let tries = own.tries;
                tracing::info!(target: "owncord_voice", ?which, tries, "own video not published");
                own.publication = Publication::Waiting(Instant::now() + retry_delay(tries));
            }
        }
    }

    /// Ends the publication of a video in room `id`; its pictures stop here
    /// at once.
    fn withdraw_video(&mut self, id: u64, which: Own) {
        let Some(own) = self.room_video(id, which) else {
            return;
        };
        if !matches!(own.publication, Publication::Live { .. }) {
            return;
        }
        let was = std::mem::replace(&mut own.publication, Publication::Withdrawing);
        let Publication::Live { video, .. } = was else {
            return;
        };
        match which {
            Own::Camera => self.camera.stop_sending(),
            Own::Screen => self.screen.stop_sending(),
        }
        self.work.spawn(async move {
            let _ = AssertUnwindSafe(video.withdraw()).catch_unwind().await;
            Done::VideoWithdrawn { id, which }
        });
    }

    /// The publication is gone: a new one follows when it is wanted.
    pub(super) fn video_withdrawn(&mut self, id: u64, which: Own) {
        if let Some(own) = self.room_video(id, which)
            && matches!(own.publication, Publication::Withdrawing)
        {
            own.publication = Publication::Rest(Instant::now() + REST);
        }
    }

    /// The connection was made anew: the room published the videos again as
    /// they were at first, without what changed since.
    pub(super) fn restore_videos(&mut self, id: u64) {
        for which in BOTH {
            if let Some(own) = self.room_video(id, which)
                && let Publication::Live { spec, video } = &own.publication
                && video.is_published()
            {
                video.follow(spec);
            }
        }
        // Whoever watches again needs a whole picture.
        self.screen.broken();
    }

    /// Replaces publications the room no longer holds.
    pub(super) fn check_videos(&mut self, id: u64) {
        for which in BOTH {
            if let Some(own) = self.room_video(id, which)
                && let Publication::Live { video, .. } = &own.publication
                && !video.is_published()
            {
                self.withdraw_video(id, which);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_camera_and_a_screen_share_the_server_s_limit() {
        let of = |cap, both| BOTH.map(|which| budget(cap, which, both));
        assert_eq!(of(0, true), [0, 0]);
        assert_eq!(of(4_000_000, false), [4_000_000; 2]);
        assert_eq!(of(4_000_000, true), [1_000_000, 3_000_000]);
        assert_eq!(of(800_000, true), [300_000, 500_000]);
        assert_eq!(of(400_000, true), [200_000, 200_000]);
        assert_eq!(of(1, true), [1, 1]);
        assert_eq!((budgeted(5, 0), budgeted(5, 3)), (5, 3));
    }
}
