//! The signed-in user: profile, DM privacy and blocked users.

use super::*;

impl ClientHandle {
    /// Saves the signed-in user's display name, about text and banner
    /// colour in `session` over REST. A field left `None` stays as it is;
    /// an empty string clears it. Every field is checked first
    /// ([`owncord_text::profile_input`]) and the whole save is refused,
    /// with no request, when any is wrong. The username sent is the
    /// user's own, never changed. Answers when the server has; the new
    /// values reach the member row through its `user_update`.
    ///
    /// # Errors
    ///
    /// [`ProfileEditError`]: a field is invalid, the session is gone or
    /// busy or has no member row for the user yet, or the server refused.
    pub async fn update_profile(
        &self,
        session: SessionId,
        changes: ProfileChanges,
    ) -> Result<(), ProfileEditError> {
        let changes = check_profile(changes)?;
        if changes.is_empty() {
            return Ok(());
        }
        let rx = self
            .session_handle(session)?
            .update_profile(changes)
            .map_err(ClientError::from)?;
        match rx.await {
            Ok(result) => Ok(result?),
            Err(_) => Err(ProfileEditError::Client(ClientError::NoSession)),
        }
    }

    /// One privacy call on `session`'s server.
    async fn privacy_call(
        &self,
        session: SessionId,
        call: PrivacyCall,
    ) -> Result<PrivacyReply, PrivacyError> {
        let rx = self
            .session_handle(session)?
            .privacy(call)
            .map_err(ClientError::from)?;
        match rx.await {
            Ok(result) => Ok(result?),
            Err(_) => Err(PrivacyError::Client(ClientError::NoSession)),
        }
    }

    /// Reads the signed-in user's direct message switches from the server
    /// of `session` (`GET /users/me/privacy`). The server owns the values;
    /// nothing is cached here.
    ///
    /// # Errors
    ///
    /// [`PrivacyError`].
    pub async fn dm_privacy(&self, session: SessionId) -> Result<DmPrivacy, PrivacyError> {
        match self
            .privacy_call(session, PrivacyCall::GetDmPrivacy)
            .await?
        {
            PrivacyReply::DmPrivacy(v) => Ok(v),
            _ => Err(PrivacyError::Failed),
        }
    }

    /// Replaces both direct message switches (`PUT /users/me/privacy`) and
    /// returns the values the server stored. Ten saves a minute.
    ///
    /// # Errors
    ///
    /// [`PrivacyError`].
    pub async fn set_dm_privacy(
        &self,
        session: SessionId,
        value: DmPrivacy,
    ) -> Result<DmPrivacy, PrivacyError> {
        match self
            .privacy_call(session, PrivacyCall::SetDmPrivacy(value))
            .await?
        {
            PrivacyReply::DmPrivacy(v) => Ok(v),
            _ => Err(PrivacyError::Failed),
        }
    }

    /// The users the signed-in user has blocked (`GET /blocks`), in the
    /// server's order. Names come from the member list.
    ///
    /// # Errors
    ///
    /// [`PrivacyError`].
    pub async fn blocked_users(&self, session: SessionId) -> Result<Vec<UserId>, PrivacyError> {
        match self.privacy_call(session, PrivacyCall::ListBlocks).await? {
            PrivacyReply::Blocks(v) => Ok(v),
            _ => Err(PrivacyError::Failed),
        }
    }

    /// Blocks `user` (`PUT /blocks/{id}`). Blocking someone already blocked
    /// succeeds. When this answers, the session's block list
    /// ([`owncord_core::DeltaKind::BlocksChanged`]) holds them.
    ///
    /// # Errors
    ///
    /// [`PrivacyError`].
    pub async fn block(&self, session: SessionId, user: UserId) -> Result<(), PrivacyError> {
        self.privacy_call(session, PrivacyCall::Block(user))
            .await
            .map(|_| ())
    }

    /// Unblocks `user` (`DELETE /blocks/{id}`). Unblocking someone who is
    /// not blocked succeeds.
    ///
    /// # Errors
    ///
    /// [`PrivacyError`].
    pub async fn unblock(&self, session: SessionId, user: UserId) -> Result<(), PrivacyError> {
        self.privacy_call(session, PrivacyCall::Unblock(user))
            .await
            .map(|_| ())
    }
}
