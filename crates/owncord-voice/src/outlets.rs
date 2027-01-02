//! Where this computer's own pictures go: to the call, and to the user's own
//! tile.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use livekit::webrtc::prelude::{I420Buffer, VideoFrame, VideoRotation};
use owncord_platform::screen::Encoded;
use tokio::time::Instant;

use crate::screen::Asks;
use crate::video::{Frame, TrackFrames};

/// Takes this computer's own pictures into the call.
pub(crate) trait PictureSink: Send + Sync + 'static {
    /// One picture. Must not block.
    fn picture(&self, frame: &VideoFrame<I420Buffer>);
    /// One picture that is video already. Whether it was taken; must not
    /// block.
    fn ready(&self, _: &Encoded) -> bool {
        false
    }
    /// Whether such video is taken now.
    fn open(&self) -> bool {
        true
    }
    /// What the call asks of who makes that video.
    fn asks(&self) -> Asks {
        Asks::default()
    }
}

/// The least time between two pictures to a call that rests: a little less
/// than half a second, so that a source that gives two a second keeps both.
const REST_EVERY: Duration = Duration::from_millis(450);

#[derive(Default)]
struct Now {
    call: Option<Arc<dyn PictureSink>>,
    /// The call has all ready-made pictures since the last keyframe. Those
    /// after a missing one cannot be shown.
    whole: bool,
    /// The call gets only a few pictures.
    rests: bool,
    /// When the call got the last one, while it rests.
    sent: Option<Instant>,
    screen: Vec<TrackFrames>,
    /// Counts the pictures.
    given: u64,
}

/// The takers of one capture's pictures, held by the capture's owner and its
/// thread.
#[derive(Default)]
pub(crate) struct Outlets(Mutex<Now>);

impl Outlets {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sends the pictures to `sink` from now on, or nowhere. Whether that is
    /// another one than before.
    pub(crate) fn send_to(&self, sink: Option<Arc<dyn PictureSink>>) -> bool {
        let mut now = self.now();
        let thin = |sink: &Arc<dyn PictureSink>| Arc::as_ptr(sink).cast::<()>();
        let same = now.call.as_ref().map(thin) == sink.as_ref().map(thin);
        now.whole &= same;
        now.call = sink;
        !same && now.call.is_some()
    }

    /// Hands the call a picture that is video already.
    pub(crate) fn give_ready(&self, picture: &Encoded) {
        // Held to the end, as in `give`.
        let mut now = self.now();
        now.given += 1;
        now.whole |= picture.key;
        now.whole = now.whole && now.call.as_ref().is_some_and(|call| call.ready(picture));
    }

    /// What the call asks of who makes its video.
    pub(crate) fn asks(&self) -> Asks {
        let now = self.now();
        // A keyframe made before the call takes it would be made for nothing.
        let Some(call) = now.call.as_ref().filter(|call| call.open()) else {
            return Asks::default();
        };
        let mut asks = call.asks();
        asks.keyframe |= !now.whole;
        asks
    }

    /// The call lost pictures: nothing goes out before the next keyframe,
    /// which is asked for.
    pub(crate) fn broken(&self) {
        self.now().whole = false;
    }

    /// The call gets only a few pictures from now on, or all of them.
    pub(crate) fn rest(&self, rests: bool) {
        let mut now = self.now();
        if now.rests != rests {
            (now.rests, now.sent) = (rests, None);
        }
    }

    /// Shows the pictures on these tracks from now on.
    pub(crate) fn show_on(&self, tracks: Vec<TrackFrames>) {
        self.now().screen = tracks;
    }

    /// The pictures go nowhere from now on, also one that is being handed on.
    pub(crate) fn clear(&self) {
        *self.now() = Now::default();
    }

    /// How many pictures there were so far.
    pub(crate) fn given(&self) -> u64 {
        self.now().given
    }

    /// Hands a picture to everybody who takes it now.
    pub(crate) fn give(&self, picture: I420Buffer) {
        let frame = VideoFrame::new(VideoRotation::VideoRotation0, picture);
        // Held to the end: whoever changes the takers knows that the old ones
        // get nothing any more. None of them blocks.
        let mut now = self.now();
        now.given += 1;
        let at = now.rests.then(Instant::now);
        let too_soon = |(at, sent): (Instant, Instant)| at.duration_since(sent) < REST_EVERY;
        if let Some(call) = &now.call
            && !at.zip(now.sent).is_some_and(too_soon)
        {
            call.picture(&frame);
            now.sent = at;
        }
        now.show(frame);
    }

    /// Shows a picture to the user alone.
    pub(crate) fn give_own(&self, picture: I420Buffer) {
        let frame = VideoFrame::new(VideoRotation::VideoRotation0, picture);
        self.now().show(frame);
    }
}

impl Now {
    fn show(&self, frame: VideoFrame<I420Buffer>) {
        if !self.screen.is_empty() {
            let frame: Arc<Frame> =
                Arc::new(VideoFrame::new(frame.rotation, Box::new(frame.buffer)));
            self.screen.iter().for_each(|s| s.push(frame.clone()));
        }
    }
}
