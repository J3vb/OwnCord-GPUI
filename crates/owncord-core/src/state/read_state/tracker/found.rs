//! New messages that only a read of the channel shows.
//!
//! They count on top of the row and stay apart from it: the read may have
//! overtaken the socket, and then the frames that are still to come tell of
//! the same messages, or carry counters from before them. Counters with
//! something unread may be from before or after: what was found is then taken
//! to be among it, until counters without anything say that it is not.

use super::*;

/// What the row of a channel may count of a message that was found in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Counted {
    unread: bool,
    mention: bool,
}

impl ReadTracker {
    /// A read of `channel` reached its end and shows `rows`: the newest
    /// messages, and whether the viewer wrote each. One the counter had not
    /// heard of was written just before the channel came on screen: too
    /// early for a live `chat_message`, and the server leaves out of its
    /// hints whoever has the channel open. The channel being read counts
    /// nothing: [`Self::sync`] reads it.
    pub fn found(
        &mut self,
        channel: ChannelId,
        rows: impl Iterator<Item = (MessageId, bool)>,
    ) -> Option<DeltaKind> {
        if self.is_reading(channel) {
            return None;
        }
        let row = self.rows.get(&channel).copied()?;
        let heard = row.last_message.max(row.last_read);
        // Of a channel that means it was empty. A thread followed just now
        // may have a history that is not new.
        if heard.is_none() && self.threads.contains(&channel) {
            return None;
        }
        let before = self.get(channel);
        let old = self.found.remove(&channel).unwrap_or_default();
        let mut new = BTreeMap::new();
        for (id, mine) in rows.filter(|(id, _)| Some(*id) > heard) {
            // The server reads a channel for who writes in it.
            if mine {
                new.clear();
            } else {
                new.insert(id, old.get(&id).copied().unwrap_or_default());
            }
        }
        if !new.is_empty() {
            self.found.insert(channel, new);
        }
        let now = self.get(channel).filter(|_| self.get(channel) != before)?;
        Some(delta(channel, now))
    }

    /// The server said the counters of `channel`: whether they may count what
    /// was found.
    pub(super) fn found_may_count(&mut self, channel: ChannelId, unread: bool, mention: bool) {
        for (_, c) in self.found.get_mut(&channel).into_iter().flatten() {
            (c.unread, c.mention) = (unread, mention);
        }
    }

    /// The server said a higher total of mentions for `channel`: it may count
    /// what was found.
    pub(super) fn found_may_mention(&mut self, channel: ChannelId) {
        for (_, c) in self.found.get_mut(&channel).into_iter().flatten() {
            c.mention = true;
        }
    }

    /// Whether the row of `channel` may count the mention in `id`.
    pub(super) fn mention_told(&self, channel: ChannelId, id: MessageId) -> bool {
        let found = self.found.get(&channel).and_then(|f| f.get(&id));
        found.is_some_and(|c| c.mention)
    }

    /// How many of the messages found in `channel` its row may count.
    fn maybe_counted(&self, channel: ChannelId) -> u32 {
        let found = self.found.get(&channel).into_iter().flatten();
        u32::try_from(found.filter(|(_, c)| c.unread).count()).unwrap_or(u32::MAX)
    }

    /// The unread messages of `row` with `id`, unless they may count it.
    pub(super) fn with_one_more(&self, channel: ChannelId, row: UnreadRow, id: MessageId) -> u32 {
        let found = self.found.get(&channel).and_then(|f| f.get(&id));
        let unread = if found.is_some_and(|c| c.unread) {
            row.unread.max(self.maybe_counted(channel))
        } else {
            row.unread.saturating_add(1)
        };
        unread.min(UNREAD_CAP)
    }

    /// `row` of `channel` with what was found.
    pub(super) fn with_found(&self, channel: ChannelId, row: UnreadRow) -> UnreadRow {
        let Some(found) = self.found.get(&channel) else {
            return row;
        };
        let all = u32::try_from(found.len()).unwrap_or(u32::MAX);
        let maybe = self.maybe_counted(channel);
        let unread = (row.unread.max(maybe)).saturating_add(all.saturating_sub(maybe));
        UnreadRow {
            unread: unread.min(UNREAD_CAP),
            last_message: newer(row.last_message, found.keys().last().copied()),
            ..row
        }
    }

    /// Makes what was found in `channel` before message `until` (all of it,
    /// without one) part of its row: no frame tells of it any more. The
    /// counters look the same.
    pub(super) fn settle_found(&mut self, channel: ChannelId, until: Option<MessageId>) {
        let maybe = self.maybe_counted(channel);
        let Some(mut found) = self.found.remove(&channel) else {
            return;
        };
        let later = until.map_or_else(BTreeMap::new, |id| found.split_off(&id));
        for id in found.keys() {
            self.note_arrived(channel, *id);
        }
        self.found.insert(channel, found);
        if let Some(row) = self.rows.get(&channel).copied() {
            let mut row = self.with_found(channel, row);
            // Those that stay may be counted too, and are not twice.
            row.unread = row.unread.max(maybe);
            self.rows.insert(channel, row);
        }
        self.found.remove(&channel);
        if !later.is_empty() {
            self.found.insert(channel, later);
        }
    }
}
