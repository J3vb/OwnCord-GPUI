//! The threads the reader follows, which count as channels do.

use std::collections::BTreeSet;

use owncord_proto::payloads::ReadyThread;
use owncord_proto::{ChannelId, MessageId};

use super::{MAX_AHEAD_OF_FOLLOW, ReadTracker, capped, delta};
use crate::delta::DeltaKind;
use crate::rows::UnreadRow;

/// Counts message `id` in `row`, unless it was heard of. Returns whether it
/// was not.
pub(super) fn one_more(row: &mut UnreadRow, id: MessageId) -> bool {
    let new = row.last_message < Some(id);
    if new {
        row.last_message = Some(id);
        row.unread = row.unread.saturating_add(1);
    }
    new
}

impl ReadTracker {
    /// `ready.threads`: the followed threads and their counters. A thread
    /// no longer in the list loses its row; without a list (a server
    /// without follows) none has one.
    pub fn ready_threads(&mut self, list: &[ReadyThread]) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        let now: BTreeSet<ChannelId> = list.iter().map(|t| t.thread.id).collect();
        for gone in self.threads.difference(&now).copied().collect::<Vec<_>>() {
            out.extend(self.unfollow(gone));
        }
        for t in list {
            let row = UnreadRow {
                unread: t.unread_count,
                mentions: t.mention_count,
                last_read: t.last_read_message_id,
                last_message: t.last_message_id,
            };
            self.told(t.thread.id, row.last_read);
            let row = self.less_queued(t.thread.id, capped(row));
            out.extend(self.set(t.thread.id, row));
        }
        self.threads = now;
        out
    }

    /// `thread` is followed now: it starts with what came before the follow
    /// was told, unless its counters are known. One followed `by_hand` here
    /// starts with its mentions and nothing else unread, unless the viewer
    /// read or wrote there before: the server counts from that point.
    pub fn follow(&mut self, thread: ChannelId, by_hand: bool) -> Option<DeltaKind> {
        if !self.threads.insert(thread) {
            return None;
        }
        let mut row = self.before_follow.remove(&thread).unwrap_or_default();
        row.unread = if by_hand && row.last_read.is_none() {
            row.mentions
        } else {
            row.unread.max(row.mentions)
        };
        self.set(thread, capped(row))
    }

    /// Keeps what came for an id without counters, in case it is a thread
    /// the reader turns out to follow.
    pub(super) fn note_before_follow(
        &mut self,
        id: ChannelId,
        change: impl FnOnce(&mut UnreadRow),
    ) {
        change(self.before_follow.entry(id).or_default());
        // The lowest id is the oldest thread.
        if self.before_follow.len() > MAX_AHEAD_OF_FOLLOW {
            self.before_follow.pop_first();
        }
    }

    /// `thread` is not followed any more, or is gone.
    pub fn unfollow(&mut self, thread: ChannelId) -> Option<DeltaKind> {
        self.before_follow.remove(&thread);
        if !self.threads.remove(&thread) {
            return None;
        }
        let old = self.rows.get(&thread).copied();
        self.channel_gone(thread);
        (old != Some(UnreadRow::default())).then(|| delta(thread, UnreadRow::default()))
    }

    /// The followed threads.
    pub fn followed(&self) -> impl Iterator<Item = ChannelId> + '_ {
        self.threads.iter().copied()
    }
}
