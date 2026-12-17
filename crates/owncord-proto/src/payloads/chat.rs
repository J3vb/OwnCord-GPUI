//! Chat frames: `chat_send`, `chat_send_ok`, `chat_message`, `channel_focus`
//! (protocol.md "Chat Messages", "Channel Focus and Read State").

use super::{ClientPayload, ServerPayload, is_false};
use crate::ids::{ChannelId, ClientMessageId, MessageId, RoleId, UserId};
use crate::{ChatMessageKind, ClientMsgType, ServerMsgType};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// Most characters (Unicode scalar values) the server accepts in a message.
pub const MAX_MESSAGE_CHARS: usize = 4000;

/// Whether `content` is over [`MAX_MESSAGE_CHARS`] (counted in Unicode
/// scalar values). The outbox and the composer share
/// this check.
pub fn message_too_long(content: &str) -> bool {
    content.chars().count() > MAX_MESSAGE_CHARS
}

/// An RFC 3339 instant as the server sends it. Kept as text; parsed where it
/// is shown, so a format change never fails a frame.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(transparent)]
pub struct Timestamp(pub String);

/// `chat_send` (client to server). Built by the outbox with a
/// `client_message_id` minted once per logical message (section 4.6).
#[derive(Serialize)]
pub struct ChatSend {
    /// Target channel or DM.
    pub channel_id: ChannelId,
    /// Message text, at most [`MAX_MESSAGE_CHARS`]; may be empty with attachments.
    pub content: String,
    /// The replied-to message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<MessageId>,
    /// With `reply_to`: ping the replied-to author.
    #[serde(skip_serializing_if = "is_false")]
    pub reply_ping: bool,
    /// Upload ids from `POST /api/v1/uploads`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    /// Retry-safe id; the same on every transport retry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_message_id: Option<ClientMessageId>,
}

impl ClientPayload for ChatSend {
    const TYPE: ClientMsgType = ClientMsgType::ChatSend;
}

impl fmt::Debug for ChatSend {
    /// Ids and sizes only, never the text (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatSend")
            .field("channel_id", &self.channel_id)
            .field("content_len", &self.content.len())
            .field("reply_to", &self.reply_to)
            .field("reply_ping", &self.reply_ping)
            .field("attachments", &self.attachments.len())
            .field("client_message_id", &self.client_message_id)
            .finish()
    }
}

/// `chat_send_ok` (server to client, direct reply matched by envelope `id`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChatSendOk {
    /// The stored message.
    pub message_id: MessageId,
    /// When it was stored.
    pub timestamp: Timestamp,
    /// Echoed when the send carried one.
    #[serde(default)]
    pub client_message_id: Option<ClientMessageId>,
    /// The ack was answered from a receipt (a retry).
    #[serde(default)]
    pub deduplicated: bool,
    /// Upload ids the send named but did not attach.
    #[serde(default)]
    pub skipped_attachment_ids: Vec<String>,
}

impl ServerPayload for ChatSendOk {
    const TYPE: ServerMsgType = ServerMsgType::ChatSendOk;
}

/// The author block of a `chat_message`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MessageAuthor {
    /// Author id.
    pub id: UserId,
    /// Author handle.
    pub username: String,
    /// Nickname; present only when the author has one.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Avatar path or URL (validated before any fetch, TLS-8).
    #[serde(default)]
    pub avatar: Option<String>,
    /// Lowercase top role name.
    #[serde(default)]
    pub role: Option<String>,
}

/// One attachment of a message (api.md, message object).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Attachment {
    /// File id (a UUID string).
    pub id: String,
    /// File name as uploaded; sanitised before display or save.
    pub filename: String,
    /// Size in bytes.
    pub size: u64,
    /// MIME type the server recorded (a hint only, IMG-2).
    #[serde(default)]
    pub mime_type: Option<String>,
    /// Server path; the client builds its own URL from the id (TLS-8).
    #[serde(default)]
    pub url: Option<String>,
    /// Image width in pixels.
    #[serde(default)]
    pub width: Option<u32>,
    /// Image height in pixels.
    #[serde(default)]
    pub height: Option<u32>,
}

/// `chat_message` (server to client, sequenced). Content-bearing: `Debug`
/// prints ids and sizes only.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct ChatMessage {
    /// Message id.
    pub id: MessageId,
    /// Channel or DM.
    pub channel_id: ChannelId,
    /// Author.
    pub user: MessageAuthor,
    /// Text (markup); plain text until parsed by `owncord-text`.
    pub content: String,
    /// The replied-to message.
    #[serde(default)]
    pub reply_to: Option<MessageId>,
    /// When it was sent.
    pub timestamp: Timestamp,
    /// Set when edited.
    #[serde(default)]
    pub edited_at: Option<Timestamp>,
    /// Attachments.
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// Pinned flag.
    #[serde(default)]
    pub pinned: bool,
    /// Mentioned users.
    #[serde(default)]
    pub mentions: Vec<UserId>,
    /// Mentioned roles.
    #[serde(default)]
    pub mention_roles: Vec<RoleId>,
    /// An authorised `@everyone`.
    #[serde(default)]
    pub mentions_everyone: bool,
    /// An authorised `@here`.
    #[serde(default)]
    pub mentions_here: bool,
    /// Echoed from the sender's `chat_send` (live frames only, not history).
    /// A value that is not a valid id reads as absent: the message is still
    /// applied, it just cannot reconcile an echo.
    #[serde(default, deserialize_with = "lenient_client_message_id")]
    pub client_message_id: Option<ClientMessageId>,
    /// A system row's kind; `None` for an ordinary message. An unknown kind
    /// decodes as `None` and the message shows as ordinary text.
    #[serde(default, deserialize_with = "message_kind")]
    pub kind: Option<ChatMessageKind>,
}

impl ServerPayload for ChatMessage {
    const TYPE: ServerMsgType = ServerMsgType::ChatMessage;
}

impl fmt::Debug for ChatMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatMessage")
            .field("id", &self.id)
            .field("channel_id", &self.channel_id)
            .field("author", &self.user.id)
            .field("content_len", &self.content.len())
            .field("attachments", &self.attachments.len())
            .field("client_message_id", &self.client_message_id)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

fn lenient_client_message_id<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<ClientMessageId>, D::Error> {
    let raw = Option::<std::borrow::Cow<'de, str>>::deserialize(d)?;
    Ok(raw.and_then(|s| ClientMessageId::parse(&s).ok()))
}

fn message_kind<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ChatMessageKind>, D::Error> {
    let raw = Option::<std::borrow::Cow<'de, str>>::deserialize(d)?;
    Ok(raw.and_then(|k| ChatMessageKind::from_wire(&k)))
}

/// `channel_focus` (client to server). Core sends exactly one per change of
/// the main pane's channel, always with `read: false` (sections 4.5, 4.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ChannelFocus {
    /// The focused channel.
    pub channel_id: ChannelId,
    /// `false` focuses and subscribes without writing read state.
    pub read: bool,
}

impl ClientPayload for ChannelFocus {
    const TYPE: ClientMsgType = ClientMsgType::ChannelFocus;
}

/// `chat_edited` (server to client, sequenced). Content-bearing: `Debug`
/// prints ids and sizes only. `attachments` is present only when an author
/// removed a file (the full remaining list).
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct ChatEdited {
    /// The edited message.
    pub message_id: MessageId,
    /// Its channel.
    pub channel_id: ChannelId,
    /// The stored text.
    pub content: String,
    /// When edited; `null` for a file removal or a call log row.
    #[serde(default)]
    pub edited_at: Option<Timestamp>,
    /// The full remaining attachment list, when it changed.
    #[serde(default)]
    pub attachments: Option<Vec<Attachment>>,
    /// Mentioned users (replaces the stored set).
    #[serde(default)]
    pub mentions: Vec<UserId>,
}

impl ServerPayload for ChatEdited {
    const TYPE: ServerMsgType = ServerMsgType::ChatEdited;
}

impl fmt::Debug for ChatEdited {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatEdited")
            .field("message_id", &self.message_id)
            .field("channel_id", &self.channel_id)
            .field("content_len", &self.content.len())
            .finish_non_exhaustive()
    }
}

/// `chat_deleted` (server to client, sequenced).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ChatDeleted {
    /// The deleted message.
    pub message_id: MessageId,
    /// Its channel.
    pub channel_id: ChannelId,
}

impl ServerPayload for ChatDeleted {
    const TYPE: ServerMsgType = ServerMsgType::ChatDeleted;
}

/// `thread_focus` (client to server): the second focus slot. `None` closes
/// it. The server does not carry it across a reconnect (section 4.5 step 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ThreadFocus {
    /// The open thread, or `null` to close the slot.
    pub thread_id: Option<ChannelId>,
}

impl ClientPayload for ThreadFocus {
    const TYPE: ClientMsgType = ClientMsgType::ThreadFocus;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_counts_characters_not_bytes() {
        assert!(!message_too_long(&"你".repeat(MAX_MESSAGE_CHARS)));
        assert!(message_too_long(&"a".repeat(MAX_MESSAGE_CHARS + 1)));
        assert!(!message_too_long(""));
    }

    #[test]
    fn chat_send_minimal_shape() {
        let s = ChatSend {
            channel_id: ChannelId::new(1).unwrap(),
            content: "hello".into(),
            reply_to: None,
            reply_ping: false,
            attachments: Vec::new(),
            client_message_id: None,
        };
        assert_eq!(
            serde_json::to_string(&s).unwrap(),
            r#"{"channel_id":1,"content":"hello"}"#
        );
    }

    #[test]
    fn content_never_reaches_debug() {
        let s = ChatSend {
            channel_id: ChannelId::new(1).unwrap(),
            content: "sentinel-content".into(),
            reply_to: None,
            reply_ping: false,
            attachments: Vec::new(),
            client_message_id: None,
        };
        assert!(!format!("{s:?}").contains("sentinel-content"));
        let m: ChatMessage = serde_json::from_str(
            r#"{"id":1,"channel_id":1,"user":{"id":1,"username":"a"},
                "content":"sentinel-content","timestamp":"2026-01-01T00:00:00Z"}"#,
        )
        .unwrap();
        assert!(!format!("{m:?}").contains("sentinel-content"));
    }

    #[test]
    fn unknown_kind_is_an_ordinary_message() {
        let m: ChatMessage = serde_json::from_str(
            r#"{"id":1,"channel_id":1,"user":{"id":1,"username":"a"},
                "content":"x","timestamp":"t","kind":"future_kind"}"#,
        )
        .unwrap();
        assert!(m.kind.is_none());
        let call: ChatMessage = serde_json::from_str(
            r#"{"id":1,"channel_id":1,"user":{"id":1,"username":"a"},
                "content":"x","timestamp":"t","kind":"call"}"#,
        )
        .unwrap();
        assert_eq!(call.kind, Some(ChatMessageKind::Call));
    }

    #[test]
    fn channel_focus_shape() {
        let f = ChannelFocus {
            channel_id: ChannelId::new(5).unwrap(),
            read: false,
        };
        assert_eq!(
            serde_json::to_string(&f).unwrap(),
            r#"{"channel_id":5,"read":false}"#
        );
    }
}
