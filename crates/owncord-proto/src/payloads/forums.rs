//! Forums (protocol.md "channels[]", "Forum posts"): a forum channel's tags
//! and rules, what a post carries on top of its thread, and the
//! `forum_post_create` frames.

use super::wire::Entries;
use super::{ClientPayload, ServerPayload, ThreadInfo};
use crate::ids::{ChannelId, ClientMessageId, MessageId, TagId, UserId};
use crate::{ClientMsgType, ServerMsgType};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Most tags on one post, and most tags one list read filters by.
pub const MAX_POST_TAGS: usize = 5;

/// Most tags of one forum.
pub const MAX_FORUM_TAGS: usize = 20;

/// Longest tag name, in characters.
pub const MAX_TAG_NAME_CHARS: usize = 20;

/// The idle period a forum's posts have when it sets none, in minutes.
const DEFAULT_AUTO_ARCHIVE: u32 = 1440;

/// One tag of a forum.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WireForumTag {
    /// The tag.
    pub id: TagId,
    /// 1 to [`MAX_TAG_NAME_CHARS`] characters.
    pub name: String,
    /// A Unicode emoji or a custom `:shortcode:`; absent without one.
    #[serde(default)]
    pub emoji: Option<String>,
    /// Its place in the list.
    #[serde(default)]
    pub position: i64,
}

fn default_auto_archive() -> u32 {
    DEFAULT_AUTO_ARCHIVE
}

/// The `forum` block of a forum channel.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ForumBlock {
    /// Its tags.
    #[serde(default)]
    pub tags: Entries<WireForumTag>,
    /// A new post needs a tag.
    #[serde(default)]
    pub require_tag: bool,
    /// Idle minutes a new post gets.
    #[serde(default = "default_auto_archive")]
    pub default_auto_archive_minutes: u32,
}

/// The opening message of a post, as the post list shows it.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct OpeningMessage {
    /// The message.
    pub id: MessageId,
    /// Who wrote it; `null` once that user is erased.
    #[serde(default)]
    pub author_id: Option<UserId>,
    /// The start of its text (markup); empty when deleted or only files.
    #[serde(default)]
    pub preview: String,
    /// Deleted.
    #[serde(default)]
    pub deleted: bool,
    /// It has files.
    #[serde(default)]
    pub has_attachments: bool,
}

impl fmt::Debug for OpeningMessage {
    /// Never the text (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpeningMessage")
            .field("id", &self.id)
            .field("preview_len", &self.preview.len())
            .field("deleted", &self.deleted)
            .field("has_attachments", &self.has_attachments)
            .finish_non_exhaustive()
    }
}

/// What a forum post's `ThreadInfo` carries on top of a thread's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct PostInfo {
    /// Its tags.
    #[serde(default)]
    pub tag_ids: Vec<TagId>,
    /// Its opening message; `null` once that is gone for good.
    #[serde(default)]
    pub first_message: Option<OpeningMessage>,
}

/// `forum_post_create` (client to server). Answered with
/// `forum_post_create_ok` or an `error`; a repeat with the same
/// `client_message_id` and content is answered with the first post.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct ForumPostCreate {
    /// The forum.
    pub channel_id: ChannelId,
    /// The title: 1 to `MAX_THREAD_NAME_CHARS` characters.
    pub name: String,
    /// The opening message; may be empty with files.
    pub content: String,
    /// Ids of uploaded files.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    /// At most [`MAX_POST_TAGS`] tags of the forum.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tag_ids: Vec<TagId>,
    /// One id for a post, kept when it is sent again.
    pub client_message_id: ClientMessageId,
}

impl ClientPayload for ForumPostCreate {
    const TYPE: ClientMsgType = ClientMsgType::ForumPostCreate;
}

impl fmt::Debug for ForumPostCreate {
    /// Never the title or the text (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ForumPostCreate")
            .field("channel_id", &self.channel_id)
            .field("name_len", &self.name.len())
            .field("content_len", &self.content.len())
            .field("attachments", &self.attachments.len())
            .field("tag_ids", &self.tag_ids)
            .finish_non_exhaustive()
    }
}

/// `forum_post_create_ok` (server to client, direct).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ForumPostCreateOk {
    /// The post; absent on a repeat by somebody who can no longer see the
    /// forum.
    #[serde(default)]
    pub thread: Option<ThreadInfo>,
    /// The opening message.
    pub message_id: MessageId,
    /// The id the post was sent under.
    #[serde(default, deserialize_with = "super::server::lenient")]
    pub client_message_id: Option<ClientMessageId>,
    /// The files the post went out without.
    #[serde(default)]
    pub skipped_attachment_ids: Vec<String>,
}

impl ServerPayload for ForumPostCreateOk {
    const TYPE: ServerMsgType = ServerMsgType::ForumPostCreateOk;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forum_block_skips_a_tag_it_cannot_read() {
        let f: ForumBlock = serde_json::from_value(serde_json::json!({
            "tags": [
                {"id": 1, "name": "Idea", "emoji": "💡", "position": 0},
                {"id": 0, "name": "bad"},
                {"id": 2, "name": "Bug"}
            ],
            "require_tag": true, "default_auto_archive_minutes": 4320
        }))
        .unwrap();
        assert_eq!((f.tags.len(), f.tags.skipped()), (2, 1));
        assert!(f.require_tag && f.tags[1].emoji.is_none());
        let bare: ForumBlock = serde_json::from_str("{}").unwrap();
        assert_eq!(bare.default_auto_archive_minutes, DEFAULT_AUTO_ARCHIVE);
    }

    #[test]
    fn nothing_of_a_post_reaches_a_log() {
        let p = ForumPostCreate {
            channel_id: ChannelId::new(9).unwrap(),
            name: "Dark mode".into(),
            content: "Please".into(),
            attachments: Vec::new(),
            tag_ids: Vec::new(),
            client_message_id: ClientMessageId::new(1_797_984_000_000, [1; 16]).unwrap(),
        };
        let shown = format!("{p:?}");
        assert!(!shown.contains("Dark") && !shown.contains("Please"));
        let first = OpeningMessage {
            id: MessageId::new(1).unwrap(),
            author_id: None,
            preview: "secret".into(),
            deleted: false,
            has_attachments: false,
        };
        assert!(!format!("{first:?}").contains("secret"));
    }
}
