//! Where this computer's own pictures go: to the call, and to the user's own
//! tile.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use livekit::webrtc::prelude::{I420Buffer, VideoFrame, VideoRotation};

use crate::video::{Frame, TrackFrames};

/// Takes this computer's own pictures into the call.
pub(crate) trait PictureSink: Send + Sync + 'static {
    /// One picture. Must not block.
    fn picture(&self, frame: &VideoFrame<I420Buffer>);
}

#[derive(Default)]
struct Now {
    call: Option<Arc<dyn PictureSink>>,
    screen: Vec<TrackFrames>,
}

/// The takers of one capture's pictures, held by the capture's owner and its
/// thread.
#[derive(Default)]
pub(crate) struct Outlets(Mutex<Now>);

impl Outlets {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sends the pictures to `sink` from now on, or nowhere.
    pub(crate) fn send_to(&self, sink: Option<Arc<dyn PictureSink>>) {
        self.now().call = sink;
    }

    /// Shows the pictures on these tracks from now on.
    pub(crate) fn show_on(&self, tracks: Vec<TrackFrames>) {
        self.now().screen = tracks;
    }

    /// The pictures go nowhere from now on, also one that is being handed on.
    pub(crate) fn clear(&self) {
        *self.now() = Now::default();
    }

    /// Hands a picture to everybody who takes it now.
    pub(crate) fn give(&self, picture: I420Buffer) {
        let frame = VideoFrame::new(VideoRotation::VideoRotation0, picture);
        // Held to the end: whoever changes the takers knows that the old ones
        // get nothing any more. None of them blocks.
        let now = self.now();
        if let Some(call) = &now.call {
            call.picture(&frame);
        }
        if !now.screen.is_empty() {
            let frame: Arc<Frame> =
                Arc::new(VideoFrame::new(frame.rotation, Box::new(frame.buffer)));
            now.screen.iter().for_each(|s| s.push(frame.clone()));
        }
    }
}
