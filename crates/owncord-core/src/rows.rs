//! Immutable rows shared by the reducer and the view models as `Arc`s
//! (section 4.1, D-10). A delta carries rows, never bare ids, so the UI
//! never reads state newer than the delta (section 4.4).

use std::fmt;
use std::sync::Arc;

use owncord_proto::payloads::{ChannelKind, ChatMessage, ReadyChannel};
use owncord_proto::{CategoryId, ChannelId, ClientMessageId, MessageId, UserId, WsErrorCode};
use owncord_text::RichText;

/// A channel in the sidebar tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelRow {
    /// Channel id.
    pub id: ChannelId,
    /// Display name (plain text, sanitised before display).
    pub name: Arc<str>,
    /// Channel type.
    pub kind: ChannelKind,
    /// Category, `None` when uncategorised.
    pub category_id: Option<CategoryId>,
    /// Category name as the channel carries it (servers without category
    /// ids send only this); `None` when empty.
    pub category: Option<Arc<str>>,
    /// Category sort position.
    pub category_position: i64,
    /// Sort position within the category.
    pub position: i64,
    /// Topic.
    pub topic: Option<Arc<str>>,
    /// The viewer may post; `None` when the server did not say.
    pub can_send: Option<bool>,
    /// NSFW label.
    pub nsfw: bool,
    /// Lock flag.
    pub private: bool,
}

impl ChannelRow {
    /// Builds a row from the wire object.
    pub fn from_wire(c: &ReadyChannel) -> Self {
        Self {
            id: c.id,
            name: Arc::from(c.name.as_str()),
            kind: c.kind,
            category_id: c.category_id,
            category: c
                .category
                .as_deref()
                .filter(|n| !n.is_empty())
                .map(Arc::from),
            category_position: c.category_position,
            position: c.position,
            topic: c.topic.as_deref().map(Arc::from),
            can_send: c.can_send,
            nsfw: c.nsfw,
            private: c.private,
        }
    }

    /// Applies a `channel_update`: the frame is the whole channel, except
    /// per-viewer verdicts, which it never carries (an absent verdict keeps
    /// the earlier value, protocol.md "channel_update").
    #[must_use]
    pub fn updated_by(&self, c: &ReadyChannel) -> Self {
        let mut next = Self::from_wire(c);
        if next.can_send.is_none() {
            next.can_send = self.can_send;
        }
        next
    }
}

/// The key of a message row: a server id, or the `client_message_id` of a
/// local echo until it is reconciled (section 4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MessageKey {
    /// A stored message.
    Server(MessageId),
    /// A local echo owned by the outbox.
    Local(ClientMessageId),
}

/// Why a local echo failed (section 4.6). A failed echo stays reconcilable
/// and keeps its text for Retry, copy or discard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailReason {
    /// No acknowledgement within 15 s.
    Timeout,
    /// The server refused it with this code (`None`: a code this build does
    /// not know).
    Refused(Option<WsErrorCode>),
    /// The id is older than the retry window: it is never re-minted, so the
    /// text can only be copied or discarded.
    Expired,
}

/// Delivery state of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    /// A stored server message.
    Delivered,
    /// A local echo waiting for its acknowledgement.
    Pending,
    /// A local echo that failed.
    Failed(FailReason),
}

/// Parses message markup for a row. The one place rows get their
/// [`RichText`]: plain text until the markup parser lands.
pub fn rich_of(content: &str) -> Arc<RichText> {
    Arc::new(RichText::plain(content))
}

/// One message in a window. Content-bearing: `Debug` prints ids and sizes.
#[derive(Clone, PartialEq, Eq)]
pub struct MessageRow {
    /// Row key.
    pub key: MessageKey,
    /// The channel or DM.
    pub channel: ChannelId,
    /// Author id.
    pub author: UserId,
    /// Author display name (display name or handle).
    pub author_name: Arc<str>,
    /// Markup text, unparsed.
    pub content: Arc<str>,
    /// `content` parsed once, off the UI thread (section 8): always built
    /// with [`rich_of`] from `content`, so the two never disagree.
    pub rich: Arc<RichText>,
    /// When sent (RFC 3339 text as the server sent it; empty for an echo
    /// that has none yet).
    pub timestamp: Arc<str>,
    /// When last edited.
    pub edited_at: Option<Arc<str>>,
    /// Number of attachments.
    pub attachments: u32,
    /// The retry-safe id, when this row was sent by this client.
    pub client_message_id: Option<ClientMessageId>,
    /// Delivery state.
    pub state: RowState,
}

impl MessageRow {
    /// A delivered row from a `chat_message` or a history entry.
    pub fn from_wire(m: &ChatMessage) -> Self {
        let name = m
            .user
            .display_name
            .as_deref()
            .filter(|n| !n.is_empty())
            .unwrap_or(&m.user.username);
        Self {
            key: MessageKey::Server(m.id),
            channel: m.channel_id,
            author: m.user.id,
            author_name: Arc::from(name),
            content: Arc::from(m.content.as_str()),
            rich: rich_of(&m.content),
            timestamp: Arc::from(m.timestamp.0.as_str()),
            edited_at: m.edited_at.as_ref().map(|t| Arc::from(t.0.as_str())),
            attachments: u32::try_from(m.attachments.len()).unwrap_or(u32::MAX),
            client_message_id: m.client_message_id,
            state: RowState::Delivered,
        }
    }

    /// Sets new markup text and its parse.
    pub fn set_content(&mut self, content: &str) {
        self.content = Arc::from(content);
        self.rich = rich_of(content);
    }

    /// The server id, for a delivered row.
    pub fn server_id(&self) -> Option<MessageId> {
        match self.key {
            MessageKey::Server(id) => Some(id),
            MessageKey::Local(_) => None,
        }
    }
}

impl fmt::Debug for MessageRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageRow")
            .field("key", &self.key)
            .field("channel", &self.channel)
            .field("author", &self.author)
            .field("content_len", &self.content.len())
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// A server member (the step-1 subset: id and name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberRow {
    /// User id.
    pub id: UserId,
    /// Display name.
    pub name: Arc<str>,
}
