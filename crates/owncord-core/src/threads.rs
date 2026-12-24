//! What the viewer asks of a thread, and what its name and archive time may be.

pub use crate::rows::{ThreadRights, ThreadRow};
use owncord_proto::{ChannelId, MessageId, TagId};
use std::fmt;

/// What the user asked to do to a thread.
#[derive(Clone, PartialEq, Eq)]
pub enum ThreadAction {
    /// Start a thread on `message` of text channel `channel`.
    Create {
        /// The parent.
        channel: ChannelId,
        /// The starter message.
        message: MessageId,
        /// 1 to 100 characters.
        name: String,
        /// One of `AUTO_ARCHIVE_MINUTES`; `None` for the default (a day).
        auto_archive_minutes: Option<u32>,
    },
    /// Change a thread (an absent field is unchanged).
    Update {
        /// The thread.
        thread: ChannelId,
        /// A new name.
        name: Option<String>,
        /// Archive or unarchive.
        archived: Option<bool>,
        /// Lock or unlock (moderators).
        locked: Option<bool>,
        /// A new idle period.
        auto_archive_minutes: Option<u32>,
        /// A forum post's tags, all of them (at most 5).
        tags: Option<Vec<TagId>>,
    },
    /// Delete a thread and its messages (moderators).
    Delete {
        /// The thread.
        thread: ChannelId,
    },
    /// Follow or unfollow a thread.
    Follow {
        /// The thread.
        thread: ChannelId,
        /// Follow (`true`) or unfollow.
        follow: bool,
    },
}

impl fmt::Debug for ThreadAction {
    /// Never the name (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Create {
                channel, message, ..
            } => f
                .debug_struct("Create")
                .field("channel", channel)
                .field("message", message)
                .finish_non_exhaustive(),
            Self::Update {
                thread,
                archived,
                locked,
                ..
            } => f
                .debug_struct("Update")
                .field("thread", thread)
                .field("archived", archived)
                .field("locked", locked)
                .finish_non_exhaustive(),
            Self::Delete { thread } => f.debug_struct("Delete").field("thread", thread).finish(),
            Self::Follow { thread, follow } => f
                .debug_struct("Follow")
                .field("thread", thread)
                .field("follow", follow)
                .finish(),
        }
    }
}

/// Whether `name` is a thread name the server would take: 1 to 100
/// characters once trimmed, on one line.
pub fn thread_name_is_valid(name: &str) -> bool {
    let t = name.trim();
    !t.is_empty()
        && t.chars().count() <= owncord_proto::payloads::MAX_THREAD_NAME_CHARS
        && !t.chars().any(char::is_control)
}

/// Whether `minutes` is an idle period the server takes.
pub fn auto_archive_is_valid(minutes: Option<u32>) -> bool {
    minutes.is_none_or(|m| owncord_proto::payloads::AUTO_ARCHIVE_MINUTES.contains(&m))
}
