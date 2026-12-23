//! Forum posts of a session.

use owncord_core::NewPost;
use owncord_core::forums::PostOutcome;

use super::*;
use crate::forums::{ForumSettings, ForumSettingsError, save_settings};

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

    /// Replaces the tags and rules of `forum` as a whole. The forum itself
    /// changes when the server says so to everyone who sees it.
    ///
    /// # Errors
    ///
    /// Why it was not saved, as [`ForumSettingsError`].
    pub fn save_forum_settings(
        &self,
        session: SessionId,
        forum: ChannelId,
        settings: ForumSettings,
    ) -> impl Future<Output = Result<(), ForumSettingsError>> + Send + use<> {
        let reg = lock(&self.inner.registry);
        let way = (reg.sessions.get(&session))
            .and_then(|e| Some((Arc::clone(e.media.as_ref()?), e.token.clone())));
        drop(reg);
        async move {
            let (transport, token) = way.ok_or(ForumSettingsError::Failed)?;
            save_settings(&transport, &token, forum, &settings).await
        }
    }
}
