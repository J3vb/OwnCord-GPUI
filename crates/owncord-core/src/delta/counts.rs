//! The joins a voice roster went through.

use std::collections::BTreeMap;

use owncord_proto::ChannelId;

/// Voice channels whose joins [`RosterCounts`] tells apart.
const COUNTED_CHANNELS: usize = 64;

/// What a voice roster went through, for the sounds of a join and a leave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RosterCounts {
    /// How often the server sent the roster again as a whole: when it moved,
    /// who is missing from it did not leave just now.
    pub resyncs: u64,
    joins: u64,
    /// The number of the last join into each channel.
    last: BTreeMap<ChannelId, u64>,
    /// The newest of those no longer in `last`.
    earlier: u64,
    /// The channel the user is in, which stays in `last`.
    mine: Option<ChannelId>,
}

impl RosterCounts {
    /// Rises whenever somebody else comes into `channel`, also for one who
    /// is gone again before the roster is looked at. Who was there when the
    /// user joined does not count.
    pub fn joins_in(&self, channel: ChannelId) -> u64 {
        self.last.get(&channel).copied().unwrap_or(self.earlier)
    }

    /// Somebody else came into `channel`.
    pub(crate) fn joined(&mut self, channel: ChannelId) {
        self.joins += 1;
        self.set(channel, self.joins);
    }

    /// The user came into `channel`: only joins there move its count now.
    pub(crate) fn entered(&mut self, channel: ChannelId) {
        self.mine = Some(channel);
        self.set(channel, self.joins_in(channel));
    }

    fn set(&mut self, channel: ChannelId, count: u64) {
        self.last.insert(channel, count);
        let others = self.last.iter().filter(|(c, _)| Some(**c) != self.mine);
        if self.last.len() > COUNTED_CHANNELS
            && let Some((&oldest, &at)) = others.min_by_key(|(_, at)| **at)
        {
            self.last.remove(&oldest);
            self.earlier = self.earlier.max(at);
        }
    }
}
