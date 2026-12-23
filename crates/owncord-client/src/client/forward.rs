//! Forwarding messages.

use super::*;
use owncord_core::ForwardAction;

impl ClientHandle {
    /// Copies a message to one target, or sends the text that goes with it.
    /// The receiver answers once the server stored or refused it. Ids come
    /// from [`Self::new_message_id`]; the same id is never posted twice.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn forward(
        &self,
        session: SessionId,
        action: ForwardAction,
    ) -> Result<oneshot::Receiver<ActionOutcome>, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::Forward {
                request: new_request_id(),
                action,
                reply,
            })?;
        Ok(rx)
    }
}
