//! What a panic in the engine's task leaves: the call ends with an error, and
//! the task goes on.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use owncord_voice_api::{DisconnectReason, VoiceError};

use super::EngineTask;

/// How long the engine waits after a failure of its own before it goes on: a
/// fault that shows at every turn keeps neither the PC nor the log busy.
pub(crate) const FAILURE_PAUSE: Duration = Duration::from_secs(1);

impl EngineTask {
    /// Ends the call that a panic broke, with an error.
    pub(super) async fn recover(&mut self) {
        tracing::error!(target: "owncord_voice", "the voice engine failed, the call ends");
        // The same fault may show again, or have come up in one of these. An
        // end that broke half way has no call any more, but still its sound.
        let ended = catch_unwind(AssertUnwindSafe(|| self.end()));
        if !matches!(ended, Ok(Some(_)))
            && catch_unwind(AssertUnwindSafe(|| self.audio.end_call())).is_err()
        {
            tracing::error!(target: "owncord_voice", "the sound of the call did not end");
        }
        if let Some(owner) = self.last.take() {
            self.failed(owner, VoiceError::Connect, DisconnectReason::ConnectionLost)
                .await;
        }
        tokio::select! {
            () = self.stop.cancelled() => {}
            () = tokio::time::sleep(FAILURE_PAUSE) => {}
        }
    }
}
