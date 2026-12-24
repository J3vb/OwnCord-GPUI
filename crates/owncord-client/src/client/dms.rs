//! Direct messages and groups.

use super::*;

impl ClientHandle {
    /// Opens (or creates) the 1:1 DM with `user` in `session`. Answers once
    /// the session's DM list holds it (a `DmsChanged` delta went out first).
    ///
    /// # Errors
    ///
    /// [`DmError`]: the session is gone or busy, or the server refused.
    pub async fn open_dm(&self, session: SessionId, user: UserId) -> Result<ChannelId, DmError> {
        let rx = self
            .session_handle(session)?
            .open_dm(user)
            .map_err(ClientError::from)?;
        match rx.await {
            Ok(result) => Ok(result?),
            Err(_) => Err(DmError::Client(ClientError::NoSession)),
        }
    }

    /// Closes a 1:1 DM or leaves a group in `session`. The DM leaves the
    /// list when the server confirms.
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::open_dm`].
    pub async fn close_dm(&self, session: SessionId, channel: ChannelId) -> Result<(), DmError> {
        let rx = self
            .session_handle(session)?
            .close_dm(channel)
            .map_err(ClientError::from)?;
        match rx.await {
            Ok(result) => Ok(result?),
            Err(_) => Err(DmError::Client(ClientError::NoSession)),
        }
    }

    /// Creates a group DM of the viewer and 2 to 9 `recipients` in `session`
    /// (`name` may be `""`). Answers the new group once the DM list holds
    /// it (a `DmsChanged` delta went out first).
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::open_dm`], and [`DmError::Rejected`] for a count or name
    /// the server refuses.
    pub async fn create_group_dm(
        &self,
        session: SessionId,
        recipients: Vec<UserId>,
        name: String,
    ) -> Result<ChannelId, DmError> {
        self.group_dm(session, GroupDmOp::Create { recipients, name })
            .await
    }

    /// Sets or (with `""`) clears a group's name. Any member may.
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::create_group_dm`].
    pub async fn rename_group_dm(
        &self,
        session: SessionId,
        channel: ChannelId,
        name: String,
    ) -> Result<(), DmError> {
        self.group_dm(session, GroupDmOp::Rename { channel, name })
            .await
            .map(drop)
    }

    /// Adds people to a group (up to 10 members in all).
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::create_group_dm`]; [`DmError::Full`] when the group would
    /// pass 10 members.
    pub async fn add_group_members(
        &self,
        session: SessionId,
        channel: ChannelId,
        users: Vec<UserId>,
    ) -> Result<(), DmError> {
        self.group_dm(session, GroupDmOp::AddMembers { channel, users })
            .await
            .map(drop)
    }

    /// Removes a member from a group. Owner only ([`DmError::Refused`]
    /// otherwise); to leave, use [`ClientHandle::close_dm`].
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::create_group_dm`].
    pub async fn remove_group_member(
        &self,
        session: SessionId,
        channel: ChannelId,
        user: UserId,
    ) -> Result<(), DmError> {
        self.group_dm(session, GroupDmOp::RemoveMember { channel, user })
            .await
            .map(drop)
    }

    /// Hands a group to another member. Owner only.
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::remove_group_member`].
    pub async fn transfer_group_owner(
        &self,
        session: SessionId,
        channel: ChannelId,
        user: UserId,
    ) -> Result<(), DmError> {
        self.group_dm(session, GroupDmOp::TransferOwner { channel, user })
            .await
            .map(drop)
    }

    /// Removes a group's icon. Any member may.
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::create_group_dm`].
    pub async fn remove_group_icon(
        &self,
        session: SessionId,
        channel: ChannelId,
    ) -> Result<(), DmError> {
        self.group_dm(session, GroupDmOp::RemoveIcon { channel })
            .await
            .map(drop)
    }

    /// Accepts a waiting message request in `session`: the sender is
    /// trusted and the conversation opens. Answers the DM once the
    /// session's DM list holds it (the request left the list first, in the
    /// same group of deltas).
    ///
    /// # Errors
    ///
    /// [`DmError::Stale`] when the request is no longer waiting (the list
    /// is read again); [`DmError::NotOpenYet`] when the accept went through
    /// but the DM list could not be read after it (the request has left; the
    /// DM arrives with its frame or the next `ready`); otherwise as
    /// [`ClientHandle::open_dm`].
    pub async fn accept_dm_request(
        &self,
        session: SessionId,
        request: DmRequestId,
    ) -> Result<ChannelId, DmError> {
        self.decide_dm_request(session, request, RequestDecision::Accept)
            .await?
            .ok_or(DmError::NotOpenYet)
    }

    /// Ignores a waiting message request: it leaves the inbox and nothing
    /// else changes. The sender cannot tell.
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::accept_dm_request`].
    pub async fn ignore_dm_request(
        &self,
        session: SessionId,
        request: DmRequestId,
    ) -> Result<(), DmError> {
        self.decide_dm_request(session, request, RequestDecision::Ignore)
            .await
            .map(drop)
    }

    /// Deletes a waiting message request (the same as ignore for the
    /// server; the held message stays in the channel).
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::accept_dm_request`].
    pub async fn delete_dm_request(
        &self,
        session: SessionId,
        request: DmRequestId,
    ) -> Result<(), DmError> {
        self.decide_dm_request(session, request, RequestDecision::Delete)
            .await
            .map(drop)
    }

    /// Blocks the sender of a waiting message request and drops the
    /// request. The session reads its block list again after it, so a block
    /// that failed half way is seen there, not guessed here.
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::accept_dm_request`].
    pub async fn block_dm_request(
        &self,
        session: SessionId,
        request: DmRequestId,
    ) -> Result<(), DmError> {
        self.decide_dm_request(session, request, RequestDecision::Block)
            .await
            .map(drop)
    }

    async fn decide_dm_request(
        &self,
        session: SessionId,
        request: DmRequestId,
        decision: RequestDecision,
    ) -> Result<Option<ChannelId>, DmError> {
        let rx = self
            .session_handle(session)?
            .decide_request(request, decision)
            .map_err(ClientError::from)?;
        match rx.await {
            Ok(result) => result.map_err(DmError::from_request),
            Err(_) => Err(DmError::Client(ClientError::NoSession)),
        }
    }

    async fn group_dm(&self, session: SessionId, op: GroupDmOp) -> Result<ChannelId, DmError> {
        let rx = self
            .session_handle(session)?
            .group_dm(op)
            .map_err(ClientError::from)?;
        match rx.await {
            Ok(result) => Ok(result?),
            Err(_) => Err(DmError::Client(ClientError::NoSession)),
        }
    }
}
