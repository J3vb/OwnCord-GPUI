//! A thread and what the viewer may do in it.

use super::*;
use crate::rows::clean_name;
use owncord_proto::payloads::ThreadInfo;
use owncord_proto::{ChannelId, MessageId, UserId};
use std::fmt;
use std::sync::Arc;

/// One thread.
#[derive(Clone, PartialEq, Eq)]
pub struct ThreadRow {
    /// The thread (a channel id; its messages are a window of that id).
    pub id: ChannelId,
    /// The channel it belongs to.
    pub parent: ChannelId,
    /// Its name.
    pub name: Arc<str>,
    /// Who started it, while known.
    pub owner: Option<UserId>,
    /// The message it was started on (none for a forum post).
    pub starter: Option<MessageId>,
    /// Read-only until unarchived.
    pub archived: bool,
    /// Locked by a moderator.
    pub locked: bool,
    /// Idle minutes before it archives itself.
    pub auto_archive_minutes: u32,
    /// User messages in it.
    pub message_count: u32,
    /// The latest reply (RFC 3339), if any.
    pub last_message_at: Option<Arc<str>>,
    /// When it was started (RFC 3339).
    pub created_at: Arc<str>,
    /// The viewer follows it; `None` while unknown (the server did not say).
    pub following: Option<bool>,
    /// A forum post's tags and opening message; `None` on any other thread.
    pub post: Option<Arc<PostRow>>,
}

/// What the viewer may change about a thread. A thread has no verdicts of
/// its own: a moderator is whoever may delete others' messages in its
/// parent channel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ThreadRights {
    /// Rename, archive and unarchive: a moderator, or whoever started it
    /// while it is not locked.
    pub manage: bool,
    /// Lock, unlock and delete, and write while it is locked.
    pub moderate: bool,
}

impl ThreadRow {
    /// What `me` may change about it, with its `parent` channel as the
    /// viewer sees it.
    pub fn rights(&self, parent: Option<&crate::ChannelRow>, me: Option<UserId>) -> ThreadRights {
        let moderate = parent.is_some_and(|c| c.can_delete_others == Some(true));
        ThreadRights {
            manage: moderate || (!self.locked && me.is_some() && self.owner == me),
            moderate,
        }
    }

    /// Whether the viewer may write in it: a locked one is for moderators.
    pub fn may_write(&self, rights: ThreadRights) -> bool {
        !self.locked || rights.moderate
    }
}

impl fmt::Debug for ThreadRow {
    /// Ids and flags only, never the name (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadRow")
            .field("id", &self.id)
            .field("parent", &self.parent)
            .field("starter", &self.starter)
            .field("archived", &self.archived)
            .field("locked", &self.locked)
            .field("message_count", &self.message_count)
            .field("following", &self.following)
            .finish_non_exhaustive()
    }
}

impl ThreadRow {
    /// A row from the wire, with `following` as known.
    pub fn from_wire(t: &ThreadInfo, following: Option<bool>) -> Self {
        Self {
            id: t.id,
            parent: t.parent_id,
            name: clean_name(&t.name),
            owner: t.owner_id,
            starter: t.starter_message_id,
            archived: t.archived,
            locked: t.locked,
            auto_archive_minutes: t.auto_archive_minutes,
            message_count: t.message_count,
            last_message_at: t.last_message_at.as_ref().map(|s| Arc::from(s.0.as_str())),
            created_at: Arc::from(t.created_at.0.as_str()),
            following,
            post: t.post.as_ref().map(|p| Arc::new(PostRow::from_wire(p))),
        }
    }

    /// Its replies: every message, but not a forum post's opening one.
    pub fn replies(&self) -> u32 {
        let opening = u32::from(self.post.is_some());
        self.message_count.saturating_sub(opening)
    }
}
