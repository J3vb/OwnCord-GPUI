//! Forum posts of a session.

use owncord_core::NewPost;
use owncord_core::forums::PostOutcome;

use super::*;

/// The outcomes one post can have: unconfirmed, then a late answer.
const OUTCOMES: usize = 4;

impl ClientHandle {
    /// Creates a forum post. The receiver says what became of it: after
    /// [`PostOutcome::Unconfirmed`] a late answer may still come, and
    /// sending the very same post again makes no second one. The post
    /// itself arrives as `DeltaKind::ThreadsChanged`, before that answer.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn create_post(
        &self,
        session: SessionId,
        post: NewPost,
    ) -> Result<mpsc::Receiver<PostOutcome>, ClientError> {
        let (reply, rx) = mpsc::channel(OUTCOMES);
        self.session_handle(session)?
            .command(SessionCommand::CreatePost {
                request: new_request_id(),
                post,
                reply,
            })?;
        Ok(rx)
    }
}
