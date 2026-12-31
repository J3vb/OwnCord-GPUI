//! What a deleted message takes out of the counters.

use super::*;

impl ReadTracker {
    /// `id` no longer exists. Kept when it is the newest message the
    /// counter of `channel` heard of.
    pub fn gone(&mut self, channel: ChannelId, id: MessageId) {
        // The frames up to this message were sent before its delete. Those of
        // newer ones may still come.
        self.settle_found(channel, MessageId::new(id.get().saturating_add(1)));
        self.missing(channel, id);
    }

    /// As [`Self::gone`], told by a read that no longer has `id`: that says
    /// nothing about the frames that are still to come.
    pub fn missing(&mut self, channel: ChannelId, id: MessageId) {
        if self.last_message(channel) == Some(id) {
            self.gone.insert(channel, id);
        }
    }

    /// `id` was deleted in a DM, where every message counts by itself: it is
    /// not unread any more. The newest message still is, whatever the count
    /// says (a `ready` may have left the deleted one out already).
    pub fn dm_message_deleted(&mut self, channel: ChannelId, id: MessageId) -> Option<DeltaKind> {
        let row = self.rows.get(&channel).copied()?;
        if row.last_read >= Some(id) || row.unread == 0 || row.unread >= UNREAD_CAP {
            return None;
        }
        let newest = row
            .last_message
            .filter(|m| self.gone.get(&channel) != Some(m));
        let unread = (row.unread - 1).max(u32::from(newest > row.last_read));
        self.set(channel, UnreadRow { unread, ..row })
    }

    /// Takes back the mention of `id`, if it was counted here and is still
    /// unread: the server's lower total is not replayed either.
    pub fn mention_deleted(&mut self, channel: ChannelId, id: MessageId) -> Option<DeltaKind> {
        if !self.counted.get_mut(&channel)?.remove(&id) {
            return None;
        }
        let row = self.rows.get(&channel).copied()?;
        if row.last_read >= Some(id) {
            return None;
        }
        let mentions = row.mentions.saturating_sub(1);
        self.set(channel, UnreadRow { mentions, ..row })
    }

    /// The list counts `row` in a DM whose deletes left nothing unread here.
    /// It holds when it is about messages this counter heard of: what it
    /// knows beyond them arrives by itself.
    pub fn still_unread(&mut self, channel: ChannelId, row: UnreadRow) -> Option<DeltaKind> {
        let now = self.rows.get(&channel).copied()?;
        let known = row.last_message <= now.last_message && row.last_message > now.last_read;
        if now.unread > 0 || row.unread == 0 || !known {
            return None;
        }
        let unread = row.unread.min(UNREAD_CAP);
        self.set(channel, UnreadRow { unread, ..now })
    }
}
