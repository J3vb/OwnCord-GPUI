//! New messages that only a read of the channel shows.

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
        let mut new = Vec::new();
        for (id, mine) in rows.filter(|(id, _)| Some(*id) > heard) {
            // The server reads a channel for who writes in it.
            if mine {
                new.clear();
            } else {
                new.push(id);
            }
        }
        let newest = *new.last()?;
        for id in &new {
            self.note_arrived(channel, *id);
        }
        // From where the first of several reads began: what is replayed late
        // may be from any of them.
        self.found.entry(channel).or_insert((heard, newest)).1 = newest;
        let more = u32::try_from(new.len()).unwrap_or(u32::MAX);
        let next = UnreadRow {
            unread: row.unread.saturating_add(more).min(UNREAD_CAP),
            last_message: Some(newest),
            ..row
        };
        self.set(channel, next)
    }

    /// `id`, a replayed message that mentions the viewer, comes after the
    /// read that [`Self::found`] it: its mention still counts, once.
    pub(super) fn mentioned_in_found(
        &mut self,
        channel: ChannelId,
        id: MessageId,
    ) -> Option<DeltaKind> {
        let (heard, newest) = *self.found.get(&channel)?;
        let row = self.rows.get(&channel).copied()?;
        let new = heard < Some(id) && id <= newest && row.last_read < Some(id);
        if !new || !self.counted.entry(channel).or_default().insert(id) {
            return None;
        }
        let mentions = row.mentions.saturating_add(1);
        self.set(channel, UnreadRow { mentions, ..row })
    }
}
