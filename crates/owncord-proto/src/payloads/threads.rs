//! Threads (protocol.md "Threads", api.md "GET /api/v1/channels/{id}/threads"):
//! `ThreadInfo` and the `thread_*` frames.

use super::chat::Timestamp;
use super::wire::Entries;
use super::{ClientPayload, PostInfo, ServerPayload};
use crate::ids::{ChannelId, MessageId, TagId, UserId};
use crate::{ClientMsgType, ServerMsgType};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Longest thread name, in Unicode scalar values after the server's
/// cleaning.
pub const MAX_THREAD_NAME_CHARS: usize = 100;

/// The idle periods a thread may archive after, in minutes.
pub const AUTO_ARCHIVE_MINUTES: [u32; 4] = [60, 1440, 4320, 10080];

/// One thread's absolute state (`ThreadInfo`).
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct ThreadInfo {
    /// The thread (a channel id).
    pub id: ChannelId,
    /// The text channel (or forum) it belongs to.
    pub parent_id: ChannelId,
    /// Its name.
    pub name: String,
    /// Who started it; `null` once that user is erased.
    pub owner_id: Option<UserId>,
    /// The message it was started on; `null` for a forum post or once the
    /// message is erased.
    pub starter_message_id: Option<MessageId>,
    /// Archived: read-only until unarchived.
    pub archived: bool,
    /// Locked by a moderator.
    pub locked: bool,
    /// Idle minutes before it archives itself.
    pub auto_archive_minutes: u32,
    /// User messages in it.
    pub message_count: u32,
    /// The latest reply; `null` for a thread with none.
    pub last_message_at: Option<Timestamp>,
    /// When it was started.
    pub created_at: Timestamp,
    /// A forum post's tags and opening message; absent on a thread of a
    /// text channel.
    #[serde(default)]
    pub post: Option<PostInfo>,
}

impl fmt::Debug for ThreadInfo {
    /// Ids and flags only, never the name (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadInfo")
            .field("id", &self.id)
            .field("parent_id", &self.parent_id)
            .field("starter_message_id", &self.starter_message_id)
            .field("archived", &self.archived)
            .field("locked", &self.locked)
            .field("message_count", &self.message_count)
            .finish_non_exhaustive()
    }
}

/// `thread_create` (client to server). Answered with `thread_create_ok` or
/// an `error` (`THREAD_EXISTS` carries the existing thread's id).
#[derive(Clone, Serialize)]
pub struct ThreadCreate {
    /// The parent text channel.
    pub channel_id: ChannelId,
    /// The starter message.
    pub message_id: MessageId,
    /// 1 to [`MAX_THREAD_NAME_CHARS`] characters.
    pub name: String,
    /// One of [`AUTO_ARCHIVE_MINUTES`]; absent means 1440.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_archive_minutes: Option<u32>,
}

impl ClientPayload for ThreadCreate {
    const TYPE: ClientMsgType = ClientMsgType::ThreadCreate;
}

impl fmt::Debug for ThreadCreate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadCreate")
            .field("channel_id", &self.channel_id)
            .field("message_id", &self.message_id)
            .field("name_len", &self.name.len())
            .finish_non_exhaustive()
    }
}

/// `thread_create_ok` (server to client, direct).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ThreadCreateOk {
    /// The new thread (or the caller's existing one, on a retry).
    pub thread: ThreadInfo,
}

impl ServerPayload for ThreadCreateOk {
    const TYPE: ServerMsgType = ServerMsgType::ThreadCreateOk;
}

/// `thread_update` (client to server): an absent field is unchanged.
#[derive(Clone, Serialize)]
pub struct ThreadUpdate {
    /// The thread.
    pub thread_id: ChannelId,
    /// A new name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Archive or unarchive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    /// Lock or unlock (moderators).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<bool>,
    /// A new idle period.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_archive_minutes: Option<u32>,
    /// A forum post's tags, all of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag_ids: Option<Vec<TagId>>,
}

impl ThreadUpdate {
    /// A patch of `thread_id` that changes nothing yet.
    pub fn new(thread_id: ChannelId) -> Self {
        Self {
            thread_id,
            name: None,
            archived: None,
            locked: None,
            auto_archive_minutes: None,
            tag_ids: None,
        }
    }
}

impl ClientPayload for ThreadUpdate {
    const TYPE: ClientMsgType = ClientMsgType::ThreadUpdate;
}

impl fmt::Debug for ThreadUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadUpdate")
            .field("thread_id", &self.thread_id)
            .field("renamed", &self.name.is_some())
            .field("archived", &self.archived)
            .field("locked", &self.locked)
            .field("auto_archive_minutes", &self.auto_archive_minutes)
            .field("tag_ids", &self.tag_ids)
            .finish()
    }
}

/// `thread_update_ok` (server to client, direct).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ThreadUpdateOk {
    /// The thread.
    pub thread_id: ChannelId,
}

impl ServerPayload for ThreadUpdateOk {
    const TYPE: ServerMsgType = ServerMsgType::ThreadUpdateOk;
}

/// `thread_delete` (client to server, moderators).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ThreadDelete {
    /// The thread.
    pub thread_id: ChannelId,
}

impl ClientPayload for ThreadDelete {
    const TYPE: ClientMsgType = ClientMsgType::ThreadDelete;
}

/// `thread_follow` (client to server).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ThreadFollow {
    /// The thread.
    pub thread_id: ChannelId,
    /// Follow (`true`) or unfollow.
    pub follow: bool,
}

impl ClientPayload for ThreadFollow {
    const TYPE: ClientMsgType = ClientMsgType::ThreadFollow;
}

/// `thread_follow_ok` (server to client, direct).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ThreadFollowOk {
    /// The thread.
    pub thread_id: ChannelId,
    /// The state the follow was left in.
    pub following: bool,
}

impl ServerPayload for ThreadFollowOk {
    const TYPE: ServerMsgType = ServerMsgType::ThreadFollowOk;
}

/// `thread_follow_update` (server to client, to the user's sockets).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ThreadFollowUpdate {
    /// The thread.
    pub thread_id: ChannelId,
    /// Followed now.
    pub following: bool,
    /// Its current state, with `following`.
    #[serde(default)]
    pub thread: Option<ThreadInfo>,
}

impl ServerPayload for ThreadFollowUpdate {
    const TYPE: ServerMsgType = ServerMsgType::ThreadFollowUpdate;
}

/// `thread_changed` (server to client, sequenced on the parent).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ThreadChanged {
    /// The thread's absolute state.
    pub thread: ThreadInfo,
}

impl ServerPayload for ThreadChanged {
    const TYPE: ServerMsgType = ServerMsgType::ThreadChanged;
}

/// `thread_deleted` (server to client).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ThreadDeleted {
    /// The parent.
    pub channel_id: ChannelId,
    /// The thread.
    pub thread_id: ChannelId,
}

impl ServerPayload for ThreadDeleted {
    const TYPE: ServerMsgType = ServerMsgType::ThreadDeleted;
}

/// `GET /api/v1/channels/{id}/threads`: one page of a channel's threads.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ThreadPage {
    /// Newest activity first, unless the read asked for the newest posts.
    pub threads: Entries<ThreadInfo>,
    /// More follow.
    pub has_more: bool,
    /// The cursor for the next page; empty without one.
    pub next_before: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_info_reads_nulls_and_the_forum_block() {
        let t: ThreadInfo = serde_json::from_value(serde_json::json!({
            "id": 91, "parent_id": 5, "name": "Release plan", "owner_id": null,
            "starter_message_id": null, "archived": false, "locked": true,
            "auto_archive_minutes": 1440, "message_count": 7,
            "last_message_at": null, "created_at": "2026-10-20T08:00:00Z",
            "post": {"tag_ids": [3], "first_message": null}
        }))
        .unwrap();
        let post = t.post.as_ref().unwrap();
        assert_eq!(post.tag_ids, [TagId::new(3).unwrap()]);
        assert!(post.first_message.is_none());
        assert!(t.locked && t.owner_id.is_none() && t.last_message_at.is_none());
        assert!(!format!("{t:?}").contains("Release"));
    }

    #[test]
    fn an_update_sends_only_what_changes() {
        let u = ThreadUpdate {
            archived: Some(true),
            ..ThreadUpdate::new(ChannelId::new(91).unwrap())
        };
        assert_eq!(
            serde_json::to_value(&u).unwrap(),
            serde_json::json!({"thread_id": 91, "archived": true})
        );
    }
}
