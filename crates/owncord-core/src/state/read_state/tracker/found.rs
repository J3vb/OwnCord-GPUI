//! New messages that only a read of the channel shows.
//!
//! They count on top of the row and stay apart from it: the read may have
//! overtaken the socket, and then the frames that are still to come tell of
//! the same messages, or carry counters from before them.

use super::*;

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
        let mut new = BTreeSet::new();
        for (id, mine) in rows.filter(|(id, _)| Some(*id) > heard) {
            // The server reads a channel for who writes in it.
            if mine {
                new.clear();
            } else {
                new.insert(id);
            }
        }
        let before = self.get(channel);
        self.found.remove(&channel);
        if !new.is_empty() {
            self.found.insert(channel, new);
        }
        let now = self.get(channel).filter(|_| self.get(channel) != before)?;
        Some(delta(channel, now))
    }

    /// `row` of `channel` with what was found.
    pub(super) fn with_found(&self, channel: ChannelId, row: UnreadRow) -> UnreadRow {
        let Some(found) = self.found.get(&channel) else {
            return row;
        };
        let more = u32::try_from(found.len()).unwrap_or(u32::MAX);
        UnreadRow {
            unread: row.unread.saturating_add(more).min(UNREAD_CAP),
            last_message: newer(row.last_message, found.last().copied()),
            ..row
        }
    }

    /// Makes what was found in `channel` before message `until` (all of it,
    /// without one) part of its row: no frame tells of it any more. The
    /// counters look the same.
    pub(super) fn settle_found(&mut self, channel: ChannelId, until: Option<MessageId>) {
        let Some(mut found) = self.found.remove(&channel) else {
            return;
        };
        let later = until.map_or_else(BTreeSet::new, |id| found.split_off(&id));
        for id in &found {
            self.note_arrived(channel, *id);
        }
        self.found.insert(channel, found);
        if let Some(row) = self.rows.get(&channel).copied() {
            let row = self.with_found(channel, row);
            self.rows.insert(channel, row);
        }
        self.found.remove(&channel);
        if !later.is_empty() {
            self.found.insert(channel, later);
        }
    }
}
