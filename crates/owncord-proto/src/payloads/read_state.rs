//! Read state frames (protocol.md "Channel Focus and Read State"):
//! `mark_read`, `mark_unread`, `read_state`, `mention_count` and `channel_activity`.

use serde::{Deserialize, Serialize};

use super::{ClientPayload, Entries, ServerPayload};
use crate::ids::{ChannelId, MessageId, UserId};
use crate::{ClientMsgType, ServerMsgType};

/// `mark_read` (client to server): reads `channel_id` up to `message_id`
/// (forward only, clamped to the newest message), or to its newest message
/// when `message_id` is `None`. 5 per second; over that the server drops
/// the frame silently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MarkRead {
    /// The channel or DM.
    pub channel_id: ChannelId,
    /// Read up to here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<MessageId>,
}

impl ClientPayload for MarkRead {
    const TYPE: ClientMsgType = ClientMsgType::MarkRead;
}

/// `mark_unread` (client to server): moves the pointer to just before
/// `message_id`, so it and every later message are unread again. Answered
/// with `read_state`, or an `error` (`NOT_FOUND`, `RATE_LIMITED`: 5 per
/// second).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MarkUnread {
    /// The channel, DM or thread.
    pub channel_id: ChannelId,
    /// The first message to be unread.
    pub message_id: MessageId,
}

impl ClientPayload for MarkUnread {
    const TYPE: ClientMsgType = ClientMsgType::MarkUnread;
}

/// `read_state` (direct, unsequenced): the caller's read pointer after an
/// accepted `mark_read` or `mark_unread`, from any of their devices. It
/// replaces the pointer and both counters outright.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ReadState {
    /// The channel or DM.
    pub channel_id: ChannelId,
    /// The pointer; `0` when nothing is read.
    pub last_read_message_id: i64,
    /// Unread messages, capped at 100.
    pub unread_count: u32,
    /// Unread mentions.
    pub mention_count: u32,
}

impl ReadState {
    /// The pointer, `None` when nothing is read.
    pub fn last_read(&self) -> Option<MessageId> {
        MessageId::new(self.last_read_message_id)
    }
}

impl ServerPayload for ReadState {
    const TYPE: ServerMsgType = ServerMsgType::ReadState;
}

/// `mention_count` (direct, unsequenced): the reader's new mention total in
/// a channel they are typically not viewing. A total, not a delta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct MentionCount {
    /// The channel.
    pub channel_id: ChannelId,
    /// The new total.
    pub count: u32,
}

impl ServerPayload for MentionCount {
    const TYPE: ServerMsgType = ServerMsgType::MentionCount;
}

/// One `channel_activity` entry: a message arrived in a channel the reader
/// is not subscribed to. The unread counters never read the mention flags
/// (`mention_count` owns the badge); notifications do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ActivityEntry {
    /// The channel (or a followed thread).
    pub channel_id: ChannelId,
    /// The message.
    pub message_id: MessageId,
    /// Its author. Absent for an NSFW channel the reader has not
    /// acknowledged.
    #[serde(default)]
    pub author_id: Option<UserId>,
    /// It names the reader with `@user`.
    pub mentions_you: bool,
    /// It pinged the reader with `@everyone`, or `@here` while present.
    pub mentions_everyone: bool,
}

/// `channel_activity` (targeted, unsequenced, about once a second): unread
/// hints for channels the reader is not viewing.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChannelActivity {
    /// The entries, ascending `message_id` per channel.
    pub channels: Entries<ActivityEntry>,
}

impl ServerPayload for ChannelActivity {
    const TYPE: ServerMsgType = ServerMsgType::ChannelActivity;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mark_read_omits_an_absent_message_id() {
        let c = ChannelId::new(5).unwrap();
        let v = serde_json::to_value(MarkRead {
            channel_id: c,
            message_id: None,
        })
        .unwrap();
        assert_eq!(v, json!({"channel_id": 5}));
        let v = serde_json::to_value(MarkRead {
            channel_id: c,
            message_id: MessageId::new(812),
        })
        .unwrap();
        assert_eq!(v, json!({"channel_id": 5, "message_id": 812}));
    }

    /// An NSFW channel the reader has not acknowledged names no author; the
    /// other channels of the frame stay readable whatever it holds.
    #[test]
    fn activity_without_an_author_keeps_the_frame() {
        let a: ChannelActivity = serde_json::from_value(json!({"channels": [
            {"channel_id": 5, "message_id": 9, "author_id": 2,
             "mentions_you": false, "mentions_everyone": false},
            {"channel_id": 6, "message_id": 10, "mentions_you": true, "mentions_everyone": false},
            {"channel_id": "x"}
        ]}))
        .unwrap();
        assert_eq!((a.channels.len(), a.channels.skipped()), (2, 1));
        assert_eq!(a.channels[0].author_id, UserId::new(2));
        assert_eq!(a.channels[1].author_id, None);
        assert!(a.channels[1].mentions_you);
    }

    #[test]
    fn read_state_zero_pointer_is_none() {
        let r: ReadState = serde_json::from_value(json!({
            "channel_id": 5, "last_read_message_id": 0, "unread_count": 3, "mention_count": 1
        }))
        .unwrap();
        assert_eq!(r.last_read(), None);
    }
}
