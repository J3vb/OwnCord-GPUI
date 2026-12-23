//! Sending, editing and reading messages, threads and pins of a session.

use owncord_proto::payloads::MessageSticker;

use super::*;

impl ClientHandle {
    /// Sends a chat message through the session's outbox.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn send_message(
        &self,
        session: SessionId,
        channel: ChannelId,
        content: String,
    ) -> Result<SendTicket, ClientError> {
        Ok(self
            .session_handle(session)?
            .send_message(channel, content)?)
    }

    /// Sends a chat message replying to `to` (the reply bar's target).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn send_reply(
        &self,
        session: SessionId,
        channel: ChannelId,
        content: String,
        to: ReplyTo,
    ) -> Result<SendTicket, ClientError> {
        Ok(self
            .session_handle(session)?
            .send_reply(channel, content, Some(to))?)
    }

    /// Sends a custom sticker of the server, replying to `to` if given.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn send_sticker(
        &self,
        session: SessionId,
        channel: ChannelId,
        sticker: MessageSticker,
        to: Option<ReplyTo>,
    ) -> Result<SendTicket, ClientError> {
        Ok(self
            .session_handle(session)?
            .send_sticker(channel, sticker, to)?)
    }

    /// Keeps `draft` as the text left in the message box of `channel`,
    /// across restarts too; an empty one drops it. Written behind.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`].
    pub fn keep_draft(
        &self,
        session: SessionId,
        channel: ChannelId,
        draft: SavedDraft,
    ) -> Result<(), ClientError> {
        let reg = lock(&self.inner.registry);
        let entry = reg.sessions.get(&session).ok_or(ClientError::NoSession)?;
        if let Some(unsent) = &entry.unsent {
            unsent.set_draft(channel, draft);
        }
        Ok(())
    }

    /// The drafts kept for the account of `session`.
    pub fn drafts(&self, session: SessionId) -> Vec<(ChannelId, SavedDraft)> {
        lock(&self.inner.registry)
            .sessions
            .get(&session)
            .and_then(|e| e.unsent.as_ref())
            .map(UnsentStore::drafts)
            .unwrap_or_default()
    }

    /// Sends the failed message `id` again under the same id. Its row turns
    /// pending at once; while offline it waits for the connection.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn retry_message(
        &self,
        session: SessionId,
        id: ClientMessageId,
    ) -> Result<(), ClientError> {
        let (reply, _) = oneshot::channel();
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::Retry { id, reply })?)
    }

    /// Drops the failed message `id`; its row goes.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn discard_message(
        &self,
        session: SessionId,
        id: ClientMessageId,
    ) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::Discard { id })?)
    }

    /// The viewer types in `channel`: the others see it, at most one signal
    /// per channel every 3 s. Nothing is sent while offline.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn typing(&self, session: SessionId, channel: ChannelId) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::Typing { channel })?)
    }

    /// Reads `session`'s message requests again after a read that failed;
    /// the deltas say how it went.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn read_requests(&self, session: SessionId) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::ReadRequests)?)
    }

    /// Marks `channels` as read without opening them (channels, DMs or
    /// threads); asked for while offline, the marks go out once connected.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn mark_read(
        &self,
        session: SessionId,
        channels: Vec<ChannelId>,
    ) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::MarkRead { channels })?)
    }

    /// Edits, deletes, reacts to or pins `message` in `channel`. The
    /// receiver answers once the server applied or refused it (see
    /// [`owncord_core::actions`]); a reaction shows at once.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn message_action(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
        action: MessageAction,
    ) -> Result<oneshot::Receiver<ActionOutcome>, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?.command(SessionCommand::Act {
            request: new_request_id(),
            channel,
            message,
            action,
            reply,
        })?;
        Ok(rx)
    }

    /// Creates, changes, deletes or follows a thread. The receiver answers
    /// once the server applied or refused it; the thread itself arrives as
    /// `DeltaKind::ThreadsChanged` (on a refused create because the
    /// message already has a thread, that thread is read and arrives too).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn thread_action(
        &self,
        session: SessionId,
        action: ThreadAction,
    ) -> Result<oneshot::Receiver<ActionOutcome>, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::ThreadAct {
                request: new_request_id(),
                action,
                reply,
            })?;
        Ok(rx)
    }

    /// Pins or unpins a channel or DM in the viewer's sidebar. The receiver
    /// answers once the server applied or refused it; the new list arrives
    /// as `DeltaKind::SidebarPinsChanged`, before that answer.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn set_sidebar_pin(
        &self,
        session: SessionId,
        channel: ChannelId,
        pinned: bool,
    ) -> Result<oneshot::Receiver<ActionOutcome>, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::SetSidebarPin {
                request: new_request_id(),
                channel,
                pinned,
                reply,
            })?;
        Ok(rx)
    }

    /// Reads a page of `channel`'s threads (open or archived, newest
    /// activity first); they also join the known set.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn load_threads(
        &self,
        session: SessionId,
        channel: ChannelId,
        query: ThreadQuery,
    ) -> Result<ThreadsReceiver, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::LoadThreads {
                channel,
                query,
                reply,
            })?;
        Ok(rx)
    }

    /// Reads `thread` alone, so it joins the known threads. The answer says
    /// whether it did, or why not.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn load_thread(
        &self,
        session: SessionId,
        thread: ChannelId,
    ) -> Result<oneshot::Receiver<owncord_core::JumpLanding>, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::LoadThread { thread, reply })?;
        Ok(rx)
    }

    /// Reads the pins of `channel`, most recently pinned first.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn load_pins(
        &self,
        session: SessionId,
        channel: ChannelId,
    ) -> Result<PinsReply, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::LoadPins { channel, reply })?;
        Ok(rx)
    }

    /// Reads `message` of `channel` alone (a thread's starter).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn load_message(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
    ) -> Result<MessageReply, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::LoadMessage {
                channel,
                message,
                reply,
            })?;
        Ok(rx)
    }

    /// Reads who reacted to `message` with `emoji`, oldest first, at most
    /// 100 (the reaction tooltip, UI-27).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn load_reaction_users(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
        emoji: &str,
    ) -> Result<ReactionUsersReply, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session_handle(session)?
            .command(SessionCommand::LoadReactionUsers {
                channel,
                message,
                emoji: emoji.to_owned(),
                reply,
            })?;
        Ok(rx)
    }

    /// Marks every channel of `session`'s server as read; DMs keep their
    /// counters. The server hears it a few channels a second.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn mark_server_read(&self, session: SessionId) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::MarkServerRead)?)
    }

    /// Reads one page of older history into `window` (section 4.8).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn load_older(&self, session: SessionId, window: WindowKey) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::LoadOlder { window })?)
    }

    /// Reads one page of newer history into a `window` that is detached
    /// from the live tail.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn load_newer(&self, session: SessionId, window: WindowKey) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::LoadNewer { window })?)
    }

    /// The reader is at the live edge of `window`: loaded history is trimmed
    /// back to the live size.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn release_history(
        &self,
        session: SessionId,
        window: WindowKey,
    ) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::ReleaseHistory { window })?)
    }

    /// Shows the newest messages of `window`: a detached window is replaced
    /// by the newest page.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn jump_to_present(
        &self,
        session: SessionId,
        window: WindowKey,
    ) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::JumpToPresent { window })?)
    }

    /// The reader saw `channel` up to `message` while scrolling through its
    /// unread messages: it is read that far. Reaching the end needs no call,
    /// the panes ([`navigate`](Self::navigate)) say so.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn mark_seen(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: owncord_proto::MessageId,
    ) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::Seen { channel, message })?)
    }

    /// Searches `session`'s server for messages: one page of hits. The
    /// request runs outside the session (no deltas); a session that ends
    /// meanwhile still answers.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] at once; the future fails with a
    /// [`SearchFailure`]. A request refused as a bad query while it named
    /// a time zone is sent once more without the zone.
    pub fn search(
        &self,
        session: SessionId,
        request: SearchRequest,
    ) -> Result<
        impl Future<Output = Result<owncord_proto::payloads::SearchPage, SearchFailure>>
        + Send
        + 'static,
        ClientError,
    > {
        let source = lock(&self.inner.registry)
            .sessions
            .get(&session)
            .map(|e| Arc::clone(&e.search))
            .ok_or(ClientError::NoSession)?;
        Ok(async move {
            let first = source.search(request.clone()).await;
            // A system time zone the server does not know is a 400 for
            // every search: ask once more without it (UTC day bounds).
            let reply = match first {
                Err(e)
                    if SearchFailure::from(&e) == SearchFailure::BadQuery
                        && request.tz.is_some() =>
                {
                    source
                        .search(SearchRequest {
                            tz: None,
                            ..request
                        })
                        .await
                }
                other => other,
            };
            reply.map_err(|e| SearchFailure::from(&e))
        })
    }

    /// Shows `window` around `message` (search hits, replies, pins): the
    /// answer is a `DeltaKind::JumpTarget` after the window's rows. Send it
    /// after (or with) the [`navigate`](Self::navigate) that shows the
    /// window; a window not open yet takes the jump when it opens.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn jump_to_message(
        &self,
        session: SessionId,
        window: WindowKey,
        message: owncord_proto::MessageId,
    ) -> Result<(), ClientError> {
        Ok(self
            .session_handle(session)?
            .command(SessionCommand::JumpToMessage { window, message })?)
    }
}
