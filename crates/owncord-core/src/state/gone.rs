//! Channels taken away while the session runs, which may come back (made
//! private and open again, archived and restored). The server keeps the
//! viewer's threads there and does not name them again, and it ends the
//! subscription without a word.

use std::collections::HashMap;
use std::sync::Arc;

use owncord_proto::ChannelId;

use super::DomainState;
use crate::delta::{DeltaKind, WindowKey};
use crate::rows::ThreadRow;

/// The channels that are away.
#[derive(Debug, Default)]
pub(super) struct Gone {
    channels: HashMap<ChannelId, GoneThreads>,
}

/// The threads known of a channel when it went.
#[derive(Debug, Default)]
struct GoneThreads {
    all: Vec<ChannelId>,
    followed: Vec<Arc<ThreadRow>>,
}

impl Gone {
    /// The viewer follows `thread` no more, or it was deleted.
    pub(super) fn unfollow(&mut self, thread: ChannelId) {
        for away in self.channels.values_mut() {
            away.followed.retain(|t| t.id != thread);
        }
    }

    /// A full `ready` names `channel`, and its followed threads itself.
    pub(super) fn named(&mut self, channel: ChannelId) {
        self.channels.remove(&channel);
    }
}

impl DomainState {
    /// Whether channel or thread `id` was taken away and is not back.
    pub fn is_gone(&self, id: ChannelId) -> bool {
        self.gone.channels.contains_key(&id)
            || self
                .gone
                .channels
                .values()
                .any(|away| away.all.contains(&id))
    }

    /// `channel` is gone, and its threads with it.
    pub(super) fn take_away(&mut self, channel: ChannelId) -> Vec<DeltaKind> {
        let (rows, mut out) = self.threads.remove_parent(channel);
        for t in &rows {
            out.extend(self.read.unfollow(t.id));
            self.windows.remove(&WindowKey(t.id));
        }
        let away = self.gone.channels.entry(channel).or_default();
        away.all.extend(rows.iter().map(|t| t.id));
        away.followed
            .extend(rows.into_iter().filter(|t| t.following == Some(true)));
        out
    }

    /// `channel` is there again: so are the threads the viewer follows in it,
    /// with nothing unread, as the channel itself.
    pub(super) fn bring_back(&mut self, channel: ChannelId) -> Vec<DeltaKind> {
        let Some(away) = self.gone.channels.remove(&channel) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for t in &away.followed {
            out.extend(self.read.follow(t.id, false));
        }
        out.extend(self.threads.put_back(away.followed));
        out
    }
}

#[cfg(test)]
mod tests {
    use owncord_proto::payloads::{
        ActivityEntry, Capabilities, ReadyChannel, ReadyThread, ThreadDeleted, ThreadFollowUpdate,
    };
    use serde_json::{Value, json};

    use super::*;
    use crate::rows::UnreadRow;

    fn c(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }

    fn channel() -> ReadyChannel {
        let channel = json!({"id": 5, "name": "dev", "type": "text", "position": 0,
            "unread_count": 0, "mention_count": 0});
        serde_json::from_value(channel).unwrap()
    }

    fn thread(id: i64) -> Value {
        json!({
            "id": id, "parent_id": 5, "name": "plan", "starter_message_id": id + 100,
            "archived": false, "locked": false, "auto_archive_minutes": 1440,
            "message_count": 3, "last_message_at": null,
            "created_at": "2026-12-19T00:00:00Z"
        })
    }

    fn followed(id: i64) -> ReadyThread {
        serde_json::from_value(json!({
            "thread": thread(id), "unread_count": 2, "mention_count": 1,
            "last_read_message_id": 0, "last_message_id": 20
        }))
        .unwrap()
    }

    fn signed_in(threads: &[i64]) -> DomainState {
        let mut s = DomainState::new();
        s.apply_ready(&[channel()], Capabilities::default(), &[], None);
        let threads: Vec<ReadyThread> = threads.iter().map(|t| followed(*t)).collect();
        s.apply_ready_threads(Some(&threads));
        s
    }

    fn hint(channel: i64, message: i64) -> ActivityEntry {
        serde_json::from_value(json!({
            "channel_id": channel, "message_id": message, "author_id": 9,
            "mentions_you": false, "mentions_everyone": false
        }))
        .unwrap()
    }

    fn follows(s: &DomainState, thread: i64) -> bool {
        (s.threads().get(c(thread))).is_some_and(|t| t.following == Some(true))
    }

    /// The server does not name the followed threads of a channel that comes
    /// back. Edge case: one unfollowed and one deleted while it was away.
    #[test]
    fn followed_threads_come_back_with_their_channel() {
        let mut s = signed_in(&[50, 51, 52]);
        s.apply_channel_delete(c(5));
        assert!(s.is_gone(c(5)) && s.is_gone(c(50)));
        assert!(!follows(&s, 50) && s.unread(c(50)).is_none());
        s.apply_thread_follow(&ThreadFollowUpdate {
            thread_id: c(51),
            following: false,
            thread: None,
        });
        s.apply_thread_deleted(&ThreadDeleted {
            thread_id: c(52),
            channel_id: c(5),
        });

        let out = s.apply_channel_upsert(&channel());
        assert!(!s.is_gone(c(5)) && !s.is_gone(c(50)));
        assert!(
            out.iter()
                .any(|d| matches!(d, DeltaKind::ThreadsChanged { .. }))
        );
        assert_eq!(
            [50, 51, 52].map(|t| follows(&s, t)),
            [true, false, false],
            "only the one still followed"
        );
        assert_eq!(s.unread(c(50)), Some(UnreadRow::default()));
        s.apply_channel_activity(&[hint(50, 21), hint(51, 22)]);
        assert_eq!(s.unread(c(50)).unwrap().unread, 1);
        assert!(s.unread(c(51)).is_none());
    }

    /// A full `ready` says itself what is followed.
    #[test]
    fn a_full_ready_forgets_what_was_away() {
        let mut s = signed_in(&[50]);
        s.apply_channel_delete(c(5));
        s.apply_ready(&[channel()], Capabilities::default(), &[], None);
        s.apply_ready_threads(Some(&[]));
        assert!(!s.is_gone(c(5)) && !s.is_gone(c(50)));
        s.apply_channel_upsert(&channel());
        assert!(!follows(&s, 50));
    }
}
