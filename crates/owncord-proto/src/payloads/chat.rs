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

/// Who posted a webhook message: shown instead of `user`, with a bot mark.
/// It has no profile and cannot be mentioned or messaged.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WebhookAuthor {
    /// The webhook; absent once it has been deleted.
    #[serde(default)]
    pub webhook_id: Option<i64>,
    /// The webhook's name or the per-message override.
    pub name: String,
    /// Attachment id of its picture.
    #[serde(default)]
    pub avatar_id: Option<String>,
}

/// The author of a message imported from an export: shown instead of `user`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ImportedAuthor {
    /// The display name in the export.
    pub name: String,
    /// Role colour as `0xRRGGBB`; a value that is not `#rrggbb` reads as absent.
    #[serde(default, deserialize_with = "hex_color")]
    pub color: Option<u32>,
}

fn hex_color<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    let raw = Option::<serde_json::Value>::deserialize(d)?;
    Ok(raw
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .and_then(|s| {
            let hex = s.strip_prefix('#')?;
            if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            u32::from_str_radix(hex, 16).ok()
        }))
}

/// A server-written row's kind. Any non-empty `kind` marks a row the server
/// wrote itself, so a kind this build does not know still counts as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessageKind {
    /// A kind this build knows.
    Known(ChatMessageKind),
    /// A kind from a newer server: a read-only server row, shown as text.
    Unknown,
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
    #[serde(default, rename = "mime")]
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
    /// The length of a voice message in milliseconds; only it has one.
    #[serde(default)]
    pub duration_ms: Option<u32>,
    /// How loud a voice message is over its length: 1 to 256 bytes,
    /// base64url without padding.
    #[serde(default)]
    pub waveform: Option<String>,
}

/// The author block of a [`ReferencedMessage`]; `null` once redacted.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReferencedAuthor {
    /// Author id.
    pub id: UserId,
    /// Author handle.
    pub username: String,
    /// Avatar path or URL (validated before any fetch, TLS-8).
    #[serde(default)]
    pub avatar: Option<String>,
}

/// `referenced_message`: the replied-to message as a snippet. A deleted
/// parent is redacted (`deleted: true`, no `user`, empty `content`).
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct ReferencedMessage {
    /// The parent.
    pub id: MessageId,
    /// Its author; `None` when redacted.
    #[serde(default)]
    pub user: Option<ReferencedAuthor>,
    /// Its text cut to 100 characters (markup, not rendered).
    #[serde(default)]
    pub content: String,
    /// The parent was deleted.
    #[serde(default)]
    pub deleted: bool,
    /// The parent has attachments.
    #[serde(default)]
    pub has_attachments: bool,
    /// Set when the parent was imported; its name is shown instead of `user`.
    #[serde(default, deserialize_with = "lenient")]
    pub imported_author: Option<ImportedAuthor>,
    /// Set when the parent came from a webhook; its name is shown instead
    /// of `user`, which is then an internal account.
    #[serde(default, deserialize_with = "lenient")]
    pub webhook_author: Option<WebhookAuthor>,
}

impl fmt::Debug for ReferencedMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReferencedMessage")
            .field("id", &self.id)
            .field("author", &self.user.as_ref().map(|u| u.id))
            .field("content_len", &self.content.len())
            .field("deleted", &self.deleted)
            .finish_non_exhaustive()
    }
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
    /// A snippet of the replied-to message, so a reply to a message that is
    /// not loaded still shows who and what. `null` when the parent is gone,
    /// in another channel, or the frame was replayed.
    #[serde(default)]
    pub referenced_message: Option<ReferencedMessage>,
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
    /// Reaction totals, in the server's order.
    #[serde(default)]
    pub reactions: Vec<super::ReactionCount>,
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
    /// A server row's kind; `None` (or an empty string) for an ordinary
    /// message.
    #[serde(default, deserialize_with = "message_kind")]
    pub kind: Option<MessageKind>,
    /// Set on a webhook message; shown instead of `user`. A malformed block
    /// reads as absent.
    #[serde(default, deserialize_with = "lenient")]
    pub webhook_author: Option<WebhookAuthor>,
    /// Set on an imported message; shown instead of `user`. A malformed
    /// block reads as absent.
    #[serde(default, deserialize_with = "lenient")]
    pub imported_author: Option<ImportedAuthor>,
    /// Link cards the server built (history reads only; live frames carry
    /// none and the cards follow in `message_link_previews`).
    #[serde(default, deserialize_with = "super::link_preview::cards")]
    pub link_previews: Vec<super::LinkPreview>,
    /// The thread started on this message (the starter only; a live frame
    /// for a new message never has one).
    #[serde(default)]
    pub thread: Option<super::ThreadInfo>,
    /// What a group DM row records, present only on the `group_*` kinds. A
    /// malformed block reads as absent.
    #[serde(default, deserialize_with = "lenient")]
    pub group_event: Option<GroupEvent>,
    /// What a DM call log row records, present only on the `call` kind. A
    /// malformed block reads as absent.
    #[serde(default, deserialize_with = "lenient")]
    pub call: Option<CallLog>,
    /// The sticker of a sticker message, whose `content` is only the
    /// fallback `[Sticker: name]`. A malformed block reads as absent, so the
    /// fallback still shows.
    #[serde(default, deserialize_with = "lenient")]
    pub sticker: Option<MessageSticker>,
    /// The poll of a poll message, whose `content` is only a readable
    /// fallback. A malformed block reads as absent, so the fallback still
    /// shows.
    #[serde(default, deserialize_with = "lenient")]
    pub poll: Option<super::MessagePoll>,
    /// Where a forwarded message comes from. A malformed block reads as
    /// absent, so the copy shows as an ordinary message.
    #[serde(default, deserialize_with = "lenient")]
    pub forward: Option<super::MessageForward>,
}

/// The `call` block of a DM call log row (protocol.md, `chat_message`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CallLog {
    /// When the first person joined.
    pub started_at: Timestamp,
    /// When the last one left; `None` while it runs.
    #[serde(default)]
    pub ended_at: Option<Timestamp>,
    /// Everybody who was in it.
    #[serde(default)]
    pub participants: Vec<UserId>,
}

/// The `sticker` block of a sticker message (protocol.md "Sticker
/// messages"). The image path is not kept: the client builds it from `id`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MessageSticker {
    /// The sticker; `None` once it was deleted from the server.
    #[serde(default)]
    pub id: Option<i64>,
    /// Its name when it was sent.
    pub name: String,
}

/// The `group_event` block of a group DM row (api.md "Group DMs",
/// protocol.md): which of its fields are set depends on the row's kind.
/// `group_add` and `group_remove` carry `target_user_id`, `group_rename` the
/// new `name` (`""` when the name was removed), `group_icon`
/// `icon_removed`, and `group_leave` nothing. A field of an unexpected
/// type reads as absent, so a newer server's block never drops the row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct GroupEvent {
    /// The user added or removed.
    #[serde(default, deserialize_with = "lenient")]
    pub target_user_id: Option<UserId>,
    /// A rename's new name.
    #[serde(default, deserialize_with = "lenient")]
    pub name: Option<String>,
    /// An icon row: the icon was removed (`true`) or set (`false`).
    #[serde(default, deserialize_with = "lenient")]
    pub icon_removed: Option<bool>,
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
            .field("webhook", &self.webhook_author.is_some())
            .field("imported", &self.imported_author.is_some())
            .field("link_previews", &self.link_previews.len())
            .field("group_event", &self.group_event.is_some())
            .field("call", &self.call.is_some())
            .field("sticker", &self.sticker.is_some())
            .field("poll", &self.poll.is_some())
            .field("forward", &self.forward.is_some())
            .finish_non_exhaustive()
    }
}

fn lenient_client_message_id<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<ClientMessageId>, D::Error> {
    let raw = Option::<std::borrow::Cow<'de, str>>::deserialize(d)?;
    Ok(raw.and_then(|s| ClientMessageId::parse(&s).ok()))
}

fn message_kind<'de, D: Deserializer<'de>>(d: D) -> Result<Option<MessageKind>, D::Error> {
    let raw = Option::<std::borrow::Cow<'de, str>>::deserialize(d)?;
    Ok(raw
        .filter(|k| !k.is_empty())
        .map(|k| ChatMessageKind::from_wire(&k).map_or(MessageKind::Unknown, MessageKind::Known)))
}

pub(super) fn lenient<'de, D: Deserializer<'de>, T: serde::de::DeserializeOwned>(
    d: D,
) -> Result<Option<T>, D::Error> {
    let raw = Option::<serde_json::Value>::deserialize(d)?;
    Ok(raw.and_then(|v| serde_json::from_value(v).ok()))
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

    fn kind_of(raw: &str) -> Option<MessageKind> {
        let m: ChatMessage = serde_json::from_str(&format!(
            r#"{{"id":1,"channel_id":1,"user":{{"id":1,"username":"a"}},
                "content":"x","timestamp":"t"{raw}}}"#
        ))
        .unwrap();
        m.kind
    }

    #[test]
    fn unknown_kind_is_still_a_server_row() {
        assert_eq!(
            kind_of(r#","kind":"future_kind""#),
            Some(MessageKind::Unknown)
        );
        assert_eq!(
            kind_of(r#","kind":"call""#),
            Some(MessageKind::Known(ChatMessageKind::Call))
        );
        assert_eq!(kind_of(r#","kind":"""#), None);
        assert_eq!(kind_of(r#","kind":null"#), None);
        assert_eq!(kind_of(""), None);
    }

    fn authors_of(raw: &str) -> ChatMessage {
        serde_json::from_str(&format!(
            r#"{{"id":1,"channel_id":1,"user":{{"id":1,"username":"hidden"}},
                "content":"x","timestamp":"t",{raw}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn webhook_and_imported_authors() {
        let m = authors_of(r#""webhook_author":{"webhook_id":4,"name":"CI","avatar_id":"f"}"#);
        let w = m.webhook_author.unwrap();
        assert_eq!((w.webhook_id, w.name.as_str()), (Some(4), "CI"));
        assert_eq!(w.avatar_id.as_deref(), Some("f"));
        let deleted = authors_of(r#""webhook_author":{"name":"CI"}"#);
        assert_eq!(deleted.webhook_author.unwrap().webhook_id, None);

        let m = authors_of(r##""imported_author":{"name":"Old","color":"#1aBc2f"}"##);
        let i = m.imported_author.unwrap();
        assert_eq!((i.name.as_str(), i.color), ("Old", Some(0x1a_bc_2f)));
        for bad in [r#""red""#, r##""#12345""##, r##""#12345g""##, "7"] {
            let m = authors_of(&format!(
                r#""imported_author":{{"name":"Old","color":{bad}}}"#
            ));
            assert_eq!(m.imported_author.unwrap().color, None, "{bad}");
        }
    }

    #[test]
    fn malformed_author_block_keeps_the_message() {
        let m = authors_of(r#""webhook_author":{"id":4},"imported_author":"x""#);
        assert!(m.webhook_author.is_none() && m.imported_author.is_none());
        assert_eq!(m.content, "x");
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

    fn group_event_of(raw: &str) -> Option<GroupEvent> {
        authors_of(raw).group_event
    }

    #[test]
    fn group_events_decode_the_doc_examples() {
        let add = authors_of(r#""kind":"group_add","group_event":{"target_user_id":12}"#);
        assert_eq!(
            add.kind,
            Some(MessageKind::Known(ChatMessageKind::GroupAdd))
        );
        assert_eq!(add.group_event.unwrap().target_user_id, UserId::new(12));
        let rename =
            group_event_of(r#""kind":"group_rename","group_event":{"name":"Raid night"}"#).unwrap();
        assert_eq!(rename.name.as_deref(), Some("Raid night"));
        let cleared = group_event_of(r#""kind":"group_rename","group_event":{"name":""}"#).unwrap();
        assert_eq!(cleared.name.as_deref(), Some(""));
        let icon =
            group_event_of(r#""kind":"group_icon","group_event":{"icon_removed":false}"#).unwrap();
        assert_eq!(icon.icon_removed, Some(false));
        let leave = group_event_of(r#""kind":"group_leave","group_event":{}"#).unwrap();
        assert_eq!(leave, GroupEvent::default());
        assert_eq!(group_event_of(r#""kind":"call""#), None);
    }

    #[test]
    fn a_call_block_reads_with_or_without_its_end() {
        let call = |raw: &str| authors_of(&format!(r#""kind":"call","call":{raw}"#)).call;
        let live =
            call(r#"{"started_at":"2026-12-22 10:00:00","ended_at":null,"participants":[1]}"#);
        assert_eq!(live.as_ref().unwrap().ended_at, None);
        assert_eq!(live.unwrap().participants, [UserId::new(1).unwrap()]);
        let ended = call(r#"{"started_at":"a","ended_at":"b","participants":[]}"#).unwrap();
        assert_eq!(ended.ended_at, Some(Timestamp("b".into())));
        assert_eq!(call("5"), None, "a malformed block drops only itself");
    }

    #[test]
    fn a_malformed_group_event_never_drops_the_row() {
        // A field of the wrong type reads as absent; a block that is not an
        // object reads as absent; unknown fields are ignored.
        let e = group_event_of(
            r#""group_event":{"target_user_id":"x","name":5,"icon_removed":"no","future":1}"#,
        )
        .unwrap();
        assert_eq!(e, GroupEvent::default());
        assert_eq!(group_event_of(r#""group_event":"nope""#), None);
        assert_eq!(group_event_of(r#""group_event":null"#), None);
        let zero = group_event_of(r#""group_event":{"target_user_id":0}"#).unwrap();
        assert_eq!(zero.target_user_id, None);
    }

    #[test]
    fn a_sticker_reads_with_its_id_or_only_its_name() {
        let sticker = |raw: &str| authors_of(raw).sticker;
        let s = sticker(r#""sticker":{"id":3,"name":"Wave","url":"/api/v1/stickers/3/image"}"#);
        assert_eq!(s.map(|s| (s.id, s.name)), Some((Some(3), "Wave".into())));
        let gone = sticker(r#""sticker":{"id":null,"name":"Wave","url":null}"#);
        assert_eq!(gone.map(|s| (s.id, s.name)), Some((None, "Wave".into())));
        for none in [
            r#""sticker":null"#,
            r#""sticker":"nope""#,
            r#""kind":"call""#,
        ] {
            assert_eq!(sticker(none), None, "{none}");
        }
    }
}
