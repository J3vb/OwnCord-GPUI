//! Posting, voting on and ending polls.

use super::*;
use owncord_core::polls::PollAction;

impl ClientHandle {
    /// Posts, votes on or ends a poll. The receiver answers once the server
    /// stored or refused it. A new poll arrives as a message, and counts
    /// through its row.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn poll_action(
        &self,
        session: SessionId,
        action: PollAction,
    ) -> Result<oneshot::Receiver<ActionOutcome>, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::PollAct {
                request: new_request_id(),
                action,
                reply,
            })?;
        Ok(rx)
    }

    /// An id for a message the caller sends itself (a poll) and may send
    /// again: the same id is never posted twice. `None` when this device's
    /// clock is unusable.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn new_message_id(
        &self,
        session: SessionId,
    ) -> Result<oneshot::Receiver<Option<owncord_proto::ClientMessageId>>, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::NewMessageId { reply })?;
        Ok(rx)
    }
}
