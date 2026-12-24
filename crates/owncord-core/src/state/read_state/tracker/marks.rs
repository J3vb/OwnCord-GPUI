//! The `mark_read`s the tracker owes: queueing, pacing and requeueing them.

use super::*;
use crate::delta::DeltaKind;
use crate::rows::UnreadRow;
use owncord_proto::{ChannelId, MessageId};
use tokio::time::Instant;

impl ReadTracker {
    /// Queues a mark up to `id`, keeping the higher of two.
    fn queue(&mut self, channel: ChannelId, id: MessageId) {
        let at = self.queued.entry(channel).or_insert(id);
        *at = (*at).max(id);
    }

    /// `channel`, being read, shows rows up to `shown`: read it that far,
    /// and clear its badge when that is its newest message.
    pub fn sync(&mut self, channel: ChannelId, shown: Option<MessageId>) -> Option<DeltaKind> {
        if !self.is_reading(channel) {
            return None;
        }
        let row = self.rows.get(&channel).copied()?;
        let gone = self
            .gone
            .get(&channel)
            .is_some_and(|id| row.last_message == Some(*id));
        if shown.is_none() && !gone {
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
        // Deleted: read as far as it, with no mark (it cannot be named).
        if gone {
            next.last_read = next.last_message;
        }
        if next.last_read >= next.last_message {
            next.unread = 0;
            next.mentions = 0;
        }
        self.set(channel, next)
    }

    /// The reader saw `channel` up to `id` without reaching its end: reads
    /// it that far. The counters follow with the server's `read_state`,
    /// except at the newest message, where nothing unread is left.
    pub fn seen(&mut self, channel: ChannelId, id: MessageId) -> Option<DeltaKind> {
        let row = self.rows.get(&channel).copied()?;
        if row.last_read >= Some(id) {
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

    /// The viewer wants `channel` read without opening it (Mark as Read):
    /// clears its badge and queues a mark up to its newest message.
    pub fn mark(&mut self, channel: ChannelId) -> Option<DeltaKind> {
        let row = self.rows.get(&channel).copied()?;
        if row.unread == 0 && row.mentions == 0 {
            return None;
        }
        let last = row.last_message?;
        if row.last_read < Some(last) {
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

    /// When queued marks may go out, if any are queued.
    pub fn next_mark_at(&self) -> Option<Instant> {
        if self.queued.is_empty() {
            return None;
        }
        Some(
            self.last_mark
                .map_or_else(Instant::now, |t| t + MARK_INTERVAL),
        )
    }

    /// The marks to send at `now`: up to [`MARK_BATCH`] queued channels,
    /// or nothing before [`MARK_INTERVAL`] has passed since the last batch.
    pub fn take_marks(&mut self, now: Instant) -> Vec<(ChannelId, MessageId)> {
        if self.queued.is_empty() || self.last_mark.is_some_and(|t| now < t + MARK_INTERVAL) {
            return Vec::new();
        }
        self.last_mark = Some(now);
        self.take(MARK_BATCH)
    }

    /// The marks to send before closing, without waiting for the interval,
    /// and no more than the server takes in one second. A batch sent just
    /// before counts against that, so some may still be dropped.
    pub fn take_last_marks(&mut self) -> Vec<(ChannelId, MessageId)> {
        self.take(MARK_BURST)
    }

    fn take(&mut self, limit: usize) -> Vec<(ChannelId, MessageId)> {
        let mut out = Vec::new();
        while out.len() < limit {
            let Some((c, id)) = self.queued.pop_first() else {
                break;
            };
            self.sent.insert(c, id);
            out.push((c, id));
        }
        out
    }

    /// A written mark may not have arrived: queue it again. The server only
    /// moves a pointer forward, so a repeat is harmless.
    pub fn connection_lost(&mut self) {
        for (c, id) in std::mem::take(&mut self.sent) {
            self.requeue(c, id);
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
