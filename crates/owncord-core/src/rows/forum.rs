//! Forums (protocol.md "Forum posts"): a forum's tags and rules, what a post
//! row carries on top of its thread, and the order of the post list.
//!
//! The order is that of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/forums/forumModel.ts`.

use super::*;
use crate::rows::clean_name;
use owncord_proto::payloads::{ForumBlock, PostInfo, WireForumTag};
use owncord_proto::{ChannelId, MessageId, TagId, UserId};
use owncord_text::{RichText, parse_cut};
use std::fmt;
use std::sync::Arc;

/// One tag of a forum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForumTag {
    /// The tag.
    pub id: TagId,
    /// Its name.
    pub name: Arc<str>,
    /// A Unicode emoji or a custom `:shortcode:`.
    pub emoji: Option<Arc<str>>,
}

impl ForumTag {
    fn from_wire(t: &WireForumTag) -> Self {
        Self {
            id: t.id,
            name: clean_name(&t.name),
            emoji: t.emoji.as_deref().filter(|e| !e.is_empty()).map(clean_name),
        }
    }
}

/// A forum channel's tags and rules; its guidelines are its topic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForumBoard {
    /// Its tags, in the admins' order.
    pub tags: Arc<[ForumTag]>,
    /// A new post needs a tag.
    pub require_tag: bool,
    /// Idle minutes a new post gets.
    pub auto_archive_minutes: u32,
}

impl ForumBoard {
    /// The board of a wire block.
    pub fn from_wire(b: &ForumBlock) -> Self {
        let mut tags: Vec<&WireForumTag> = b.tags.iter().collect();
        tags.sort_by_key(|t| (t.position, t.id));
        Self {
            tags: tags.into_iter().map(ForumTag::from_wire).collect(),
            require_tag: b.require_tag,
            auto_archive_minutes: b.default_auto_archive_minutes,
        }
    }

    /// Tag `id`, while the forum has it.
    pub fn tag(&self, id: TagId) -> Option<&ForumTag> {
        self.tags.iter().find(|t| t.id == id)
    }
}

/// The server cuts the preview of a post's opening message to this many
/// characters.
pub const POST_PREVIEW_CHARS: usize = 200;

/// A post's opening message, as the post list shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct Opening {
    /// The message.
    pub message: MessageId,
    /// Who wrote it, while known.
    pub author: Option<UserId>,
    /// The start of its text, parsed once.
    pub preview: Arc<RichText>,
    /// Deleted: no text.
    pub deleted: bool,
    /// It has files.
    pub has_files: bool,
}

impl fmt::Debug for Opening {
    /// Never the text (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Opening")
            .field("message", &self.message)
            .field("preview_len", &self.preview.text().len())
            .field("deleted", &self.deleted)
            .field("has_files", &self.has_files)
            .finish_non_exhaustive()
    }
}

/// What a forum post carries on top of its thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostRow {
    /// Its tags; one the forum no longer has is not shown.
    pub tags: Arc<[TagId]>,
    /// Its opening message; `None` once that is gone for good.
    pub opening: Option<Opening>,
}

impl PostRow {
    pub(crate) fn from_wire(p: &PostInfo) -> Self {
        Self {
            tags: p.tag_ids.as_slice().into(),
            opening: p.first_message.as_ref().map(|m| Opening {
                message: m.id,
                author: m.author_id,
                preview: Arc::new(parse_cut(&m.preview, POST_PREVIEW_CHARS)),
                deleted: m.deleted,
                has_files: m.has_attachments,
            }),
        }
    }
}

/// The order of a post list, newest first either way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ForumSort {
    /// By the last message in the post.
    #[default]
    Activity,
    /// By when the post was made.
    Created,
}

/// Where a post stands in the list: the greater rank comes first. The same
/// order as the server's pages, so live posts and paged ones mix.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PostRank {
    at: Option<Arc<str>>,
    id: ChannelId,
}

impl PostRank {
    /// The rank of `row` under `sort`.
    pub fn of(row: &ThreadRow, sort: ForumSort) -> Self {
        let last = row.last_message_at.as_ref().unwrap_or(&row.created_at);
        Self {
            // Every server time reaches a row in one layout, so times
            // compare as text. An id only grows: it is the age of a post.
            at: (sort == ForumSort::Activity).then(|| Arc::clone(last)),
            id: row.id,
        }
    }
}

/// Whether `row` has one of `tags`; every post does when there are none.
pub fn has_a_tag(row: &ThreadRow, tags: &[TagId]) -> bool {
    tags.is_empty() || (row.post.as_ref()).is_some_and(|p| p.tags.iter().any(|t| tags.contains(t)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The preview is the start of the opening message: a spoiler that the
    /// server's cut opens stays hidden.
    #[test]
    fn a_preview_hides_the_spoiler_it_cuts() {
        let shown = |text: &str| {
            let info: PostInfo = serde_json::from_value(serde_json::json!({
                "tag_ids": [],
                "first_message": {
                    "id": 5, "author_id": 2, "preview": text,
                    "deleted": false, "has_attachments": false
                }
            }))
            .unwrap();
            let opening = PostRow::from_wire(&info).opening.unwrap();
            opening.preview.one_line("(-)", |_| None)
        };
        let long = format!("so ||{}||", "a".repeat(300));
        let cut: String = long.chars().take(POST_PREVIEW_CHARS).collect();
        assert_eq!(shown(&cut), "so (-)");
        assert_eq!(shown("a || b"), "a || b");
    }

    #[test]
    fn tags_come_in_the_admins_order() {
        let b: ForumBlock = serde_json::from_value(serde_json::json!({
            "tags": [{"id": 2, "name": "Bug", "position": 1, "emoji": ""},
                     {"id": 5, "name": "Idea", "position": 0, "emoji": "💡"}]
        }))
        .unwrap();
        let board = ForumBoard::from_wire(&b);
        let names: Vec<&str> = board.tags.iter().map(|t| &*t.name).collect();
        assert_eq!(names, ["Idea", "Bug"]);
        assert!(board.tag(TagId::new(2).unwrap()).unwrap().emoji.is_none());
    }
}
