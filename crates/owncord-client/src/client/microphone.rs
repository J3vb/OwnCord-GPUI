//! The microphone outside a call: its level, the test in which the user hears
//! themselves, and another try after it did not open.

use super::*;

/// Who has the microphone open outside a call.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct MicPreviews {
    /// How many [`MicWatch`]es live.
    watches: usize,
    /// How many [`MicTest`]s.
    tests: usize,
}

impl MicPreviews {
    pub(super) fn wanted(self) -> MicPreview {
        match (self.tests, self.watches) {
            (0, 0) => MicPreview::Off,
            (0, _) => MicPreview::Level,
            _ => MicPreview::Hear,
        }
    }
}

/// Lets the user hear themselves as others would
/// ([`ClientHandle::test_microphone`]) until it is dropped or a call starts.
#[must_use = "dropping it ends the test"]
pub struct MicTest {
    inner: Arc<Inner>,
}

impl MicTest {
    /// Nothing can be heard: no microphone or no output opens.
    pub fn failed(&self) -> bool {
        self.inner.engine.mic_preview_failed()
    }
}

impl std::fmt::Debug for MicTest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MicTest").finish_non_exhaustive()
    }
}

impl Drop for MicTest {
    fn drop(&mut self) {
        let previews = &self.inner.mic_previews;
        previews.send_modify(|p| p.tests = p.tests.saturating_sub(1));
    }
}

/// Shows what the microphone hears ([`ClientHandle::watch_microphone`]);
/// dropping the last one closes a microphone no call uses.
#[must_use = "dropping it stops watching"]
pub struct MicWatch {
    inner: Arc<Inner>,
}

impl MicWatch {
    /// The loudest level since the last reading; `None` while the
    /// microphone is not open. Quick: made for a timer on the UI thread.
    pub fn level(&self) -> Option<owncord_voice_api::MicLevel> {
        self.inner.engine.mic_level()
    }
}

impl std::fmt::Debug for MicWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MicWatch").finish_non_exhaustive()
    }
}

impl Drop for MicWatch {
    fn drop(&mut self) {
        let previews = &self.inner.mic_previews;
        previews.send_modify(|p| p.watches = p.watches.saturating_sub(1));
    }
}

impl ClientHandle {
    /// Keeps the microphone open for its level until the result is dropped,
    /// in a call or not. Nothing is sent, and in a muted call the
    /// microphone stays closed.
    pub fn watch_microphone(&self) -> MicWatch {
        self.inner.mic_previews.send_modify(|p| p.watches += 1);
        MicWatch {
            inner: Arc::clone(&self.inner),
        }
    }

    /// Tries the microphones that did not open for the call once more. How it
    /// went shows in the call's status; a busy engine drops the ask.
    pub fn retry_microphone(&self) {
        self.inner
            .engine
            .submit(VoiceDirective::RetryMicrophone)
            .ok();
    }

    /// Plays what the microphone would send on the chosen output while the
    /// result lives, outside a call. A call that starts ends the test: drop
    /// it then.
    pub fn test_microphone(&self) -> MicTest {
        self.inner.mic_previews.send_modify(|p| p.tests += 1);
        MicTest {
            inner: Arc::clone(&self.inner),
        }
    }
}
