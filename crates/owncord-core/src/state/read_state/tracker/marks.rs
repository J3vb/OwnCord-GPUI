//! The `mark_read`s the tracker owes: queueing, pacing and requeueing them.

use super::*;
use crate::delta::DeltaKind;
use crate::rows::UnreadRow;
use owncord_proto::{ChannelId, MessageId};
use tokio::time::Instant;

/// How many messages can come before an own one that was sent earlier.
const ARRIVED_KEPT: usize = 16;

impl ReadTracker {
    /// The server said that the pointer of `channel` is at `last_read`.
    pub(super) fn told(&mut self, channel: ChannelId, last_read: Option<MessageId>) {
        if let Some(id) = last_read {
            let far = self.furthest.entry(channel).or_insert(id);
            *far = (*far).max(id);
        }
    }

    /// `id` was counted as unread in `channel`.
    pub(super) fn note_arrived(&mut self, channel: ChannelId, id: MessageId) {
        let ids = self.arrived.entry(channel).or_default();
        if ids.len() >= ARRIVED_KEPT {
            ids.pop_front();
        }
        ids.push_back(id);
    }

    /// The viewer wrote `m`, and messages sent after it came first: only
    /// those are unread. The server's total follows if one is a mention.
    pub(super) fn wrote_before(&mut self, row: UnreadRow, m: &ChatMessage) -> Option<DeltaKind> {
        let c = m.channel_id;
        if row.last_read >= Some(m.id) || self.furthest.get(&c) >= Some(&m.id) {
            return None;
        }
        self.held.remove(&c);
        let ids = self.arrived.get(&c).into_iter().flatten();
        let after = u32::try_from(ids.filter(|id| **id > m.id).count()).unwrap_or(u32::MAX);
        let next = UnreadRow {
            unread: row.unread.min(after.max(1)),
            mentions: 0,
            last_read: Some(m.id),
            ..row
        };
        self.set(c, next)
    }

    /// Queues a mark up to `id`, keeping the higher of two.
    pub(super) fn queue(&mut self, channel: ChannelId, id: MessageId) {
        let at = self.queued.entry(channel).or_insert(id);
        *at = (*at).max(id);
    }

    /// `channel`, on screen, is being marked unread: until the hold ends
    /// nothing in it is read, and a mark not sent yet is withdrawn.
    pub fn hold(&mut self, channel: ChannelId) {
        match self.queued.remove(&channel) {
            Some(id) => self.withdrawn.insert(channel, id),
            None => self.withdrawn.remove(&channel),
        };
        self.repeats.remove(&channel);
        self.sent.remove(&channel);
        if self.panes.is_live(channel) {
            self.held.insert(channel, !self.panes.is_reading(channel));
        }
    }

    /// Another server is on screen: the reader left every held channel.
    pub fn release_all(&mut self) {
        self.held.clear();
    }

    /// The mark did not happen: what is on screen counts as read again.
    pub fn release(&mut self, channel: ChannelId) {
        self.held.remove(&channel);
        if let Some(id) = self.withdrawn.remove(&channel) {
            self.queue(channel, id);
        }
    }

    /// `channel`, being read, shows rows up to `shown`: read it that far,
    /// and clear its badge when that is its newest message.
    pub fn sync(&mut self, channel: ChannelId, shown: Option<MessageId>) -> Option<DeltaKind> {
        if !self.is_reading(channel) {
            return None;
        }
        self.settle_found(channel, None);
        let row = self.rows.get(&channel).copied()?;
        let gone = self
            .gone
            .get(&channel)
            .is_some_and(|id| row.last_message == Some(*id));
        // Nothing to show: unless a message is known to be on its way, there
        // is none.
        if shown.is_none() && !gone && row.last_message.is_some() {
            return None;
        }
        if let Some(shown) = shown
            && row.last_read < Some(shown)
        {
            self.queue(channel, shown);
        }
        let mut next = UnreadRow {
            last_read: newer(row.last_read, shown),
            last_message: newer(row.last_message, shown),
            ..row
        };
        // A deleted one is read, but it cannot be named in a mark. The
        // pointer stays, for what comes on screen in its place.
        if gone || next.last_read >= next.last_message {
            next.unread = 0;
            next.mentions = 0;
        }
        self.set(channel, next)
    }

    /// The reader saw `channel` up to `id` without reaching its end: reads
    /// it that far. The counters follow with the server's `read_state`,
    /// except at the newest message, where nothing unread is left. Nothing in
    /// a held channel is.
    pub fn seen(&mut self, channel: ChannelId, id: MessageId) -> Option<DeltaKind> {
        self.settle_found(channel, None);
        let row = self.rows.get(&channel).copied()?;
        if row.last_read >= Some(id) || self.held.contains_key(&channel) {
            return None;
        }
        self.queue(channel, id);
        let mut next = UnreadRow {
            last_read: Some(id),
            ..row
        };
        if next.last_read >= next.last_message {
            next.unread = 0;
            next.mentions = 0;
        }
        self.set(channel, next)
    }

    /// The viewer wants `channel` read (Mark as Read), open or not: clears
    /// its badge, queues a mark up to its newest message and ends a hold.
    pub fn mark(&mut self, channel: ChannelId) -> Option<DeltaKind> {
        let held = self.held.remove(&channel).is_some();
        self.settle_found(channel, None);
        let row = self.rows.get(&channel).copied()?;
        if row.unread == 0 && row.mentions == 0 && !held {
            return None;
        }
        let last = row.last_message?;
        // The answer to a Mark Unread may still be on its way: the counters
        // do not show it, and this mark goes after it.
        if row.last_read < Some(last) || held {
            self.queue(channel, last);
        }
        self.set(channel, read_up_to(row, last))
    }

    /// `row` as the server sent it, less what a mark still queued reads (it
    /// was asked for while offline).
    pub(super) fn less_queued(&self, channel: ChannelId, row: UnreadRow) -> UnreadRow {
        match self.queued.get(&channel) {
            Some(mark) if row.last_message <= Some(*mark) => read_up_to(row, *mark),
            _ => row,
        }
    }

    /// When queued marks may go out, or a written one has waited long enough
    /// for its answer.
    pub fn next_mark_at(&self) -> Option<Instant> {
        let queued = (!self.queued.is_empty()).then(|| {
            self.last_mark
                .map_or_else(Instant::now, |t| t + MARK_INTERVAL)
        });
        let unanswered = (self.sent.values().filter(|s| !s.repeat))
            .map(|s| s.at + MARK_ANSWER)
            .min();
        queued.into_iter().chain(unanswered).min()
    }

    /// The marks to send at `now`: up to [`MARK_BATCH`] queued channels,
    /// or nothing before [`MARK_INTERVAL`] has passed since the last batch.
    /// A mark nothing answered is one of them, once.
    pub fn take_marks(&mut self, now: Instant) -> Vec<(ChannelId, MessageId)> {
        let unanswered: Vec<(ChannelId, MessageId)> = (self.sent.iter())
            .filter(|(_, s)| !s.repeat && s.at + MARK_ANSWER <= now)
            .map(|(c, s)| (*c, s.id))
            .collect();
        for (c, id) in unanswered {
            self.requeue(c, id);
            self.repeats.insert(c);
        }
        if self.queued.is_empty() || self.last_mark.is_some_and(|t| now < t + MARK_INTERVAL) {
            return Vec::new();
        }
        self.last_mark = Some(now);
        self.take(MARK_BATCH, now)
    }

    /// The marks to send before closing, without waiting for the interval,
    /// and no more than the server takes in one second. A batch sent just
    /// before counts against that, so some may still be dropped.
    pub fn take_last_marks(&mut self) -> Vec<(ChannelId, MessageId)> {
        self.take(MARK_BURST, Instant::now())
    }

    fn take(&mut self, limit: usize, now: Instant) -> Vec<(ChannelId, MessageId)> {
        let mut out = Vec::new();
        while out.len() < limit {
            let Some((c, id)) = self.queued.pop_first() else {
                break;
            };
            let repeat = self.repeats.remove(&c);
            self.sent.insert(
                c,
                SentMark {
                    id,
                    at: now,
                    repeat,
                },
            );
            out.push((c, id));
        }
        out
    }

    /// A written mark may not have arrived: queue it again. The server only
    /// moves a pointer forward, so a repeat is harmless.
    pub fn connection_lost(&mut self) {
        for (c, mark) in std::mem::take(&mut self.sent) {
            self.requeue(c, mark.id);
        }
    }

    /// A mark that could not be written goes back in the queue.
    pub fn requeue(&mut self, channel: ChannelId, id: MessageId) {
        self.sent.remove(&channel);
        if self.rows.contains_key(&channel) && !self.held.contains_key(&channel) {
            self.queue(channel, id);
        }
    }
}
