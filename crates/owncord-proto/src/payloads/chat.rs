//! Chat frames: `chat_send`, `chat_send_ok`, `chat_message`, `channel_focus`
//! (protocol.md "Chat Messages", "Channel Focus and Read State").

use super::message::{Attachment, CallLog, lenient};
use super::{ClientPayload, ServerPayload, is_false};
use crate::ids::{ChannelId, ClientMessageId, MessageId, RoleId, UserId};
use crate::{ClientMsgType, ServerMsgType};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Most characters (Unicode scalar values) the server accepts in a message.
pub const MAX_MESSAGE_CHARS: usize = 4000;

/// Whether `content` is over [`MAX_MESSAGE_CHARS`] (counted in Unicode
/// scalar values). The outbox and the composer share
/// this check.
pub fn message_too_long(content: &str) -> bool {
    content.chars().count() > MAX_MESSAGE_CHARS
}

/// A server time as RFC 3339, whichever of its two layouts the server wrote
/// (`wire::rfc3339`). Kept as text; parsed where it is shown, so a format
/// change never fails a frame.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(transparent)]
pub struct Timestamp(#[serde(deserialize_with = "super::wire::time")] pub String);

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
    /// Sends this custom sticker of the server; `content` and `attachments`
    /// are then empty and `client_message_id` is required.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sticker_id: Option<i64>,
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
    /// The final block of a DM call log row: the call ended.
    #[serde(default, deserialize_with = "lenient")]
    pub call: Option<CallLog>,
    /// Mentioned roles, resolved again from the new text.
    #[serde(default)]
    pub mention_roles: Vec<RoleId>,
    /// An authorised `@everyone` or `@here` in the new text.
    #[serde(default)]
    pub mentions_everyone: bool,
    /// It was `@here`.
    #[serde(default)]
    pub mentions_here: bool,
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
    use super::super::ChatMessage;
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
            sticker_id: None,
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
            sticker_id: None,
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
