//! The microphone test: what the microphone would send is played back to the
//! user, outside a call.
//!
//! The rules follow J3vb/OwnCord `Client/src-tauri/src/native_voice/mic_test.rs`
//! (AGPL-3.0): the frames take the way of a call, through the same processing
//! and the same mixer, only their sink is a ring of that mixer instead of a
//! published track.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::capture::FrameSink;
use super::frames::FRAME;
use super::mixer::{PeerFeed, PeerKey, Sound};
use super::system::{Shared, lock};

/// The test that runs, if one does.
#[derive(Default)]
pub(super) struct HearSelf {
    track: Mutex<Option<PeerKey>>,
    /// No device plays it.
    failed: AtomicBool,
}

struct Loopback(Mutex<PeerFeed>);

impl FrameSink for Loopback {
    fn capture(&self, frame: &[i16; FRAME]) {
        // What does not fit is lost: no device plays.
        lock(&self.0).push(frame);
    }
}

impl HearSelf {
    /// Plays what the microphone would send. Outside a call only.
    pub(super) fn start(&self, shared: &Shared) {
        let mut track = lock(&self.track);
        if track.is_some() {
            return;
        }
        self.failed.store(false, Ordering::Release);
        let feed = shared.control().add(None, Sound::Voice);
        *track = Some(feed.key());
        shared.capture.processing.set_hears_self(true);
        let sink: Arc<dyn FrameSink> = Arc::new(Loopback(Mutex::new(feed)));
        shared.capture.set_sink(Some(sink));
    }

    /// Ends the test; the microphone's frames go nowhere then. Whether one
    /// ran.
    pub(super) fn stop(&self, shared: &Shared) -> bool {
        let Some(key) = lock(&self.track).take() else {
            return false;
        };
        shared.capture.set_sink(None);
        shared.capture.processing.set_hears_self(false);
        shared.control().remove(key);
        true
    }

    /// Nobody can hear it, or it can be heard again.
    pub(super) fn set_failed(&self, failed: bool) {
        self.failed.store(failed, Ordering::Release);
    }

    pub(super) fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}
