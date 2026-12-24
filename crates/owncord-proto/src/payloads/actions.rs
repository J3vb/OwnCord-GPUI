//! Message actions: edit, delete, reactions and pins (protocol.md
//! "chat_edit", "chat_delete", "chat_bulk_deleted", "chat_pinned",
//! "Reactions").

use super::{ClientPayload, ServerPayload};
use crate::ids::{ChannelId, MessageId, UserId};
use crate::{ClientMsgType, ServerMsgType};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// Longest reaction the server accepts, in Unicode scalar values: a custom
/// shortcode (32) and its two colons.
pub const MAX_REACTION_CHARS: usize = 34;

/// Whether `emoji` is a reaction the server would accept: not empty, at
/// most [`MAX_REACTION_CHARS`] and free of control characters.
pub fn reaction_is_valid(emoji: &str) -> bool {
    !emoji.is_empty()
        && emoji.chars().count() <= MAX_REACTION_CHARS
        && !emoji.chars().any(char::is_control)
}

/// `chat_edit` (client to server). Own messages only; the server answers
/// with a `chat_edited` broadcast or an `error` carrying the request id.
#[derive(Clone, Serialize)]
pub struct ChatEdit {
    /// The edited message.
    pub message_id: MessageId,
    /// The new text, at most `MAX_MESSAGE_CHARS`.
    pub content: String,
}

impl ClientPayload for ChatEdit {
    const TYPE: ClientMsgType = ClientMsgType::ChatEdit;
}

impl fmt::Debug for ChatEdit {
    /// Ids and sizes only, never the text (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatEdit")
            .field("message_id", &self.message_id)
            .field("content_len", &self.content.len())
            .finish()
    }
}

/// `chat_delete` (client to server).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ChatDelete {
    /// The message.
    pub message_id: MessageId,
}

impl ClientPayload for ChatDelete {
    const TYPE: ClientMsgType = ClientMsgType::ChatDelete;
}

/// The payload of `reaction_add` and `reaction_remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReactionTarget {
    /// The message.
    pub message_id: MessageId,
    /// A Unicode emoji or a custom `:shortcode:`.
    pub emoji: String,
}

/// `reaction_add` (client to server).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct ReactionAdd(pub ReactionTarget);

impl ClientPayload for ReactionAdd {
    const TYPE: ClientMsgType = ClientMsgType::ReactionAdd;
}

/// `reaction_remove` (client to server).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct ReactionRemove(pub ReactionTarget);

impl ClientPayload for ReactionRemove {
    const TYPE: ClientMsgType = ClientMsgType::ReactionRemove;
}

/// What a `reaction_update` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReactionAction {
    /// One user added the emoji.
    Add,
    /// One user removed it.
    Remove,
}

fn known_action<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ReactionAction>, D::Error> {
    let raw = std::borrow::Cow::<'de, str>::deserialize(d)?;
    Ok(match raw.as_ref() {
        "add" => Some(ReactionAction::Add),
        "remove" => Some(ReactionAction::Remove),
        _ => None,
    })
}

/// `reaction_update` (server to client, sequenced): one user's change.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReactionUpdate {
    /// The message.
    pub message_id: MessageId,
    /// Its channel.
    pub channel_id: ChannelId,
    /// The emoji.
    pub emoji: String,
    /// Who reacted.
    pub user_id: UserId,
    /// Added or removed; `None` for a change a newer server names, which
    /// this build cannot apply.
    #[serde(deserialize_with = "known_action")]
    pub action: Option<ReactionAction>,
}

impl ServerPayload for ReactionUpdate {
    const TYPE: ServerMsgType = ServerMsgType::ReactionUpdate;
}

/// One emoji's total on a message (history rows and `chat_message`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReactionCount {
    /// The emoji.
    pub emoji: String,
    /// How many users reacted with it.
    pub count: u32,
    /// The viewer is one of them.
    #[serde(default)]
    pub me: bool,
}

/// `chat_pinned` (server to client, sequenced): the new pin state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ChatPinned {
    /// The message.
    pub message_id: MessageId,
    /// Its channel.
    pub channel_id: ChannelId,
    /// Pinned now.
    pub pinned: bool,
}

impl ServerPayload for ChatPinned {
    const TYPE: ServerMsgType = ServerMsgType::ChatPinned;
}

/// `chat_bulk_deleted` (server to client, sequenced): soft deletes, each
/// handled as a `chat_deleted`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChatBulkDeleted {
    /// The channel.
    pub channel_id: ChannelId,
    /// The deleted messages, newest first.
    pub ids: Vec<MessageId>,
}

impl ServerPayload for ChatBulkDeleted {
    const TYPE: ServerMsgType = ServerMsgType::ChatBulkDeleted;
}

/// `GET /api/v1/channels/{id}/messages/{messageId}/reactions/{emoji}/users`
/// reply: who reacted with one emoji, oldest first, at most 100.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReactionUsers {
    /// The users.
    #[serde(default)]
    pub users: Vec<ReactionUser>,
}

/// One user of [`ReactionUsers`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReactionUser {
    /// User id.
    pub id: UserId,
    /// Handle.
    pub username: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ClientFrame;

    #[test]
    fn reaction_frames_carry_their_own_type() {
        let target = ReactionTarget {
            message_id: MessageId::new(7).unwrap(),
            emoji: "👍".into(),
        };
        let add = ClientFrame::new(None, &ReactionAdd(target.clone()))
            .to_json()
            .unwrap();
        assert_eq!(
            add,
            r#"{"type":"reaction_add","payload":{"message_id":7,"emoji":"👍"}}"#
        );
        let remove = ClientFrame::new(None, &ReactionRemove(target))
            .to_json()
            .unwrap();
        assert!(remove.starts_with(r#"{"type":"reaction_remove""#));
    }

    #[test]
    fn an_unknown_reaction_action_keeps_the_frame() {
        let ok: ReactionUpdate = serde_json::from_str(
            r#"{"message_id":1,"channel_id":2,"emoji":"x","user_id":3,"action":"remove"}"#,
        )
        .unwrap();
        assert_eq!(ok.action, Some(ReactionAction::Remove));
        let newer: ReactionUpdate = serde_json::from_str(
            r#"{"message_id":1,"channel_id":2,"emoji":"x","user_id":3,"action":"toggle"}"#,
        )
        .unwrap();
        assert_eq!(newer.action, None);
    }

    #[test]
    fn reaction_validity_follows_the_server_rule() {
        assert!(reaction_is_valid("👍"));
        assert!(reaction_is_valid(&format!(":{}:", "a".repeat(32))));
        assert!(!reaction_is_valid(&format!(":{}:", "a".repeat(33))));
        assert!(!reaction_is_valid(""));
        assert!(!reaction_is_valid("a\u{7}"));
    }

    #[test]
    fn edit_text_never_reaches_debug() {
        let e = ChatEdit {
            message_id: MessageId::new(1).unwrap(),
            content: "sentinel-content".into(),
        };
        assert!(!format!("{e:?}").contains("sentinel-content"));
    }
}
