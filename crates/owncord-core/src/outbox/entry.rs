//! One unsent message and its state, and what an acknowledgement did.

use super::*;
use crate::rows::FailReason;
use owncord_proto::payloads::{Attachment, MessageSticker};
use owncord_proto::{ChannelId, ClientMessageId, MessageId, RequestId};
use owncord_text::RichText;
use std::sync::Arc;
use tokio::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EntryState {
    Pending,
    Failed(FailReason),
}

#[derive(Clone)]
pub(super) struct Entry {
    pub(super) id: ClientMessageId,
    pub(super) channel: ChannelId,
    pub(super) content: Arc<str>,
    /// `content` parsed once for every echo built from it.
    pub(super) rich: Arc<RichText>,
    pub(super) reply: Option<ReplyTo>,
    /// Its files: placeholders while `held`, then the uploads.
    pub(super) files: Arc<[Attachment]>,
    /// The sticker of a sticker message; `content` is then what the server
    /// will call it, and is not sent.
    pub(super) sticker: Option<MessageSticker>,
    /// When the server may forget the uploads (server-corrected Unix ms).
    pub(super) files_until: Option<u64>,
    /// Waits for its uploads: nothing is written.
    pub(super) held: bool,
    pub(super) state: EntryState,
    /// The server refused its old id, which came from a clock that was wrong.
    pub(super) reminted: bool,
    /// Envelope id of the latest frame written for it.
    pub(super) request: Option<RequestId>,
    /// When the latest frame was handed to the writer.
    pub(super) written_at: Option<Instant>,
    /// Transport re-sends written after an `auth_ok`.
    pub(super) resends: u8,
    /// A frame of it was handed to a connection: the server may have it.
    pub(super) sent: bool,
    /// To be written once its turn comes; its acknowledgement time has not
    /// started.
    pub(super) owed: bool,
    /// It was queued while offline, so it waits out slow mode. A message
    /// sent while connected does not: the server's refusal is its answer.
    pub(super) queued: bool,
    /// The envelope id the sender asked for.
    pub(super) asked: Option<RequestId>,
}

impl Entry {
    pub(super) fn files_gone(&self, now_ms: u64) -> bool {
        self.files_until.is_some_and(|t| now_ms >= t)
    }
}

impl std::fmt::Debug for Entry {
    /// Ids and sizes only, never the text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Entry")
            .field("id", &self.id)
            .field("channel", &self.channel)
            .field("content_len", &self.content.len())
            .field("reply", &self.reply)
            .field("files", &self.files.len())
            .field("held", &self.held)
            .field("state", &self.state)
            .field("resends", &self.resends)
            .finish_non_exhaustive()
    }
}

/// What an acknowledgement did.
#[derive(Clone, PartialEq, Eq)]
pub enum Ack {
    /// The entry became a server row; the caller reconciles the echo.
    Reconciled {
        /// The echo's id.
        local: ClientMessageId,
        /// Its channel.
        channel: ChannelId,
        /// Its text (to build the row when only `chat_send_ok` came).
        content: Arc<str>,
        /// The text parsed.
        rich: Arc<RichText>,
        /// The message it replies to, if any.
        reply: Option<MessageId>,
        /// The files it named.
        files: Arc<[Attachment]>,
        /// The sticker it is.
        sticker: Option<MessageSticker>,
    },
    /// Already acknowledged (a duplicate ack); nothing to do.
    AlreadyAcked,
    /// Not an entry of this outbox.
    Unknown,
}

impl std::fmt::Debug for Ack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Reconciled { local, channel, .. } => f
                .debug_struct("Reconciled")
                .field("local", local)
                .field("channel", channel)
                .finish_non_exhaustive(),
            Self::AlreadyAcked => f.write_str("AlreadyAcked"),
            Self::Unknown => f.write_str("Unknown"),
        }
    }
}
