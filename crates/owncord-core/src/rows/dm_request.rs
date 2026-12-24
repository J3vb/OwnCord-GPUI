//! A DM message request and the state of the inbox.

use crate::rows::{clean_name, rich_of};
use owncord_proto::payloads::{DmRequest, DmRequestItem, DmRequestPreview, DmRequestSender};
use owncord_proto::{ChannelId, DmRequestId, MessageId, UserId};
use owncord_text::RichText;
use std::fmt;
use std::sync::Arc;

/// Who sent a request. The sender's avatar is not kept on purpose: it can
/// be a stranger-controlled URL, and nothing may fetch it before the viewer
/// accepts (protocol.md `dm_request`).
#[derive(Clone, PartialEq, Eq)]
pub struct RequestSender {
    /// User id.
    pub id: UserId,
    /// Handle.
    pub username: Arc<str>,
    /// Nickname; empty when unset.
    pub display_name: Arc<str>,
}

impl RequestSender {
    fn from_wire(s: &DmRequestSender) -> Self {
        Self {
            id: s.id,
            username: clean_name(&s.username),
            display_name: clean_name(&s.display_name),
        }
    }
}

impl fmt::Debug for RequestSender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestSender")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// The held first message, as plain text. Never rendered with embeds,
/// link previews or media: the sender is a stranger.
#[derive(Clone, PartialEq, Eq)]
pub struct RequestPreview {
    /// The held message's id.
    pub message: Option<MessageId>,
    /// Its text, parsed whole as a DM's preview is; shown as one plain
    /// line.
    pub content: Arc<RichText>,
    /// When it was sent (RFC 3339).
    pub at: Arc<str>,
}

impl RequestPreview {
    fn from_wire(p: &DmRequestPreview) -> Self {
        Self {
            message: p.message_id,
            content: rich_of(&p.content),
            at: Arc::from(p.timestamp.as_str()),
        }
    }
}

impl fmt::Debug for RequestPreview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestPreview")
            .field("message", &self.message)
            .field("content_len", &self.content.text().len())
            .finish_non_exhaustive()
    }
}

/// One waiting request. Content-bearing: `Debug` prints ids and sizes.
#[derive(Clone, PartialEq, Eq)]
pub struct RequestRow {
    /// The request's id (decisions name it).
    pub id: DmRequestId,
    /// The DM channel that holds the message. It is not in the DM list
    /// until the request is accepted.
    pub channel: ChannelId,
    /// Who sent it.
    pub sender: RequestSender,
    /// The held message; `None` when the server sent none.
    pub preview: Option<RequestPreview>,
    /// When the request was staged (RFC 3339); empty when unknown.
    pub created_at: Arc<str>,
}

impl RequestRow {
    pub(crate) fn from_item(r: &DmRequestItem) -> Self {
        Self {
            id: r.id,
            channel: r.channel_id,
            sender: RequestSender::from_wire(&r.sender),
            preview: r.preview.as_ref().map(RequestPreview::from_wire),
            created_at: Arc::from(r.created_at.as_str()),
        }
    }

    pub(crate) fn from_frame(r: &DmRequest) -> Self {
        Self {
            id: r.id,
            channel: r.channel_id,
            sender: RequestSender::from_wire(&r.sender),
            preview: r.preview.as_ref().map(RequestPreview::from_wire),
            created_at: Arc::from(r.created_at.as_str()),
        }
    }
}

impl fmt::Debug for RequestRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestRow")
            .field("id", &self.id)
            .field("channel", &self.channel)
            .field("sender", &self.sender.id)
            .field("preview", &self.preview)
            .finish_non_exhaustive()
    }
}

/// Where the list stands.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum InboxState {
    /// It was not read yet, or is read again after a failure.
    #[default]
    Reading,
    /// It was read; frames keep it up to date.
    Ready,
    /// The last read failed. What the frames brought is still held.
    Failed,
}
