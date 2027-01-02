//! The ways a message gets into the outbox.

use super::*;
use crate::rows::rich_of;
use owncord_proto::payloads::{Attachment, MessageSticker, message_too_long};
use owncord_proto::{ChannelId, ClientMessageId};
use std::sync::Arc;

impl Outbox {
    /// Whether there is room for `content` among the entries.
    pub(super) fn admit(&self, content: &str) -> Result<(), OutboxError> {
        if message_too_long(content) {
            return Err(OutboxError::TooLong);
        }
        if self.entries.len() >= MAX_OUTBOX_ENTRIES
            || self.bytes().saturating_add(content.len()) > MAX_OUTBOX_BYTES
        {
            return Err(OutboxError::Full);
        }
        Ok(())
    }

    /// Adds a message with an id minted once from `millis` (already
    /// `max(server-corrected now, retry floor)`) and `random`.
    ///
    /// # Errors
    ///
    /// [`OutboxError::Empty`], [`OutboxError::TooLong`] or
    /// [`OutboxError::Full`].
    pub fn enqueue(
        &mut self,
        channel: ChannelId,
        content: &str,
        millis: u64,
        random: [u8; 16],
    ) -> Result<ClientMessageId, OutboxError> {
        self.enqueue_reply(channel, content, None, millis, random)
    }

    /// [`Outbox::enqueue`] for a message that may reply to another.
    ///
    /// # Errors
    ///
    /// As [`Outbox::enqueue`].
    pub fn enqueue_reply(
        &mut self,
        channel: ChannelId,
        content: &str,
        reply: Option<ReplyTo>,
        millis: u64,
        random: [u8; 16],
    ) -> Result<ClientMessageId, OutboxError> {
        if content.trim().is_empty() {
            return Err(OutboxError::Empty);
        }
        self.push(
            channel,
            content,
            reply,
            Arc::default(),
            None,
            millis,
            random,
        )
    }

    /// Adds a sticker message. Its row reads as the server's will.
    ///
    /// # Errors
    ///
    /// As [`Outbox::enqueue`]; [`OutboxError::Empty`] for a deleted sticker.
    pub fn enqueue_sticker(
        &mut self,
        channel: ChannelId,
        sticker: MessageSticker,
        reply: Option<ReplyTo>,
        millis: u64,
        random: [u8; 16],
    ) -> Result<ClientMessageId, OutboxError> {
        if sticker.id.is_none() {
            return Err(OutboxError::Empty);
        }
        let content = format!("[Sticker: {}]", sticker.name);
        let files = Arc::default();
        self.push(
            channel,
            &content,
            reply,
            files,
            Some(sticker),
            millis,
            random,
        )
    }

    /// Adds a message with files, held until [`Outbox::release`]. Its text
    /// may be empty; `files` are what the echo shows meanwhile.
    ///
    /// # Errors
    ///
    /// As [`Outbox::enqueue`]; [`OutboxError::Empty`] for no files.
    pub fn enqueue_held(
        &mut self,
        channel: ChannelId,
        content: &str,
        reply: Option<ReplyTo>,
        files: Arc<[Attachment]>,
        millis: u64,
        random: [u8; 16],
    ) -> Result<ClientMessageId, OutboxError> {
        if files.is_empty() {
            return Err(OutboxError::Empty);
        }
        self.push(channel, content, reply, files, None, millis, random)
    }

    #[expect(clippy::too_many_arguments, reason = "the fields of one entry")]
    pub(super) fn push(
        &mut self,
        channel: ChannelId,
        content: &str,
        reply: Option<ReplyTo>,
        files: Arc<[Attachment]>,
        sticker: Option<MessageSticker>,
        millis: u64,
        random: [u8; 16],
    ) -> Result<ClientMessageId, OutboxError> {
        self.admit(content)?;
        let id = ClientMessageId::new(millis, random).ok_or(OutboxError::Expired)?;
        self.entries.push_back(Entry {
            id,
            channel,
            content: Arc::from(content),
            rich: rich_of(content),
            reply,
            held: !files.is_empty(),
            files,
            sticker,
            files_until: None,
            state: EntryState::Pending,
            request: None,
            written_at: None,
            resends: 0,
            reminted: false,
            sent: false,
            owed: false,
            queued: false,
            asked: None,
        });
        self.keep();
        Ok(id)
    }
}
