//! Unread and mention counters, and the `mark_read`s owed, as the domain state
//! exposes them.

use super::*;
mod tracker;
use crate::delta::{DeltaKind, WindowKey};
use owncord_proto::ChannelId;
use tokio::time::Instant;
pub use tracker::{MARK_BATCH, MARK_INTERVAL, ReadPanes, ReadTracker};

/// The DM close and `dm_channel_open` counts at one moment
/// ([`DomainState::dm_marks`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmMarks {
    /// DM closes so far.
    pub closes: u64,
    /// `dm_channel_open` frames so far.
    pub opens: u64,
}

impl DomainState {
    /// The panes as read state sees them.
    pub fn set_read_panes(&mut self, panes: ReadPanes) -> Vec<DeltaKind> {
        self.read.set_panes(panes);
        self.read_sync()
    }

    /// Another server is on screen: nothing of this one is being read, and
    /// a channel marked unread is no longer held.
    pub fn leave_reading(&mut self) {
        self.read.release_all();
    }

    /// Marks every channel of the server and every followed thread as read;
    /// DMs keep their counters.
    pub fn mark_channels_read(&mut self) -> Vec<DeltaKind> {
        let read = &mut self.read;
        let followed: Vec<ChannelId> = read.followed().collect();
        (self.channels.keys().copied().chain(followed))
            .filter_map(|c| read.mark(c))
            .collect()
    }

    /// Reads each conversation being read up to the newest row its window
    /// shows, once the window is live and misses nothing below that row.
    pub(super) fn read_sync(&mut self) -> Vec<DeltaKind> {
        let reading: Vec<ChannelId> = self.read.reading().collect();
        let mut out = Vec::new();
        for c in reading {
            let Some(win) = self.windows.get(&WindowKey(c)).filter(|w| w.vouches()) else {
                continue;
            };
            let shown = win.rows.keys().next_back().copied();
            out.extend(self.read.sync(c, shown));
        }
        out
    }

    /// Tells the counters whether the window of `channel` may miss messages,
    /// before a frame moves them.
    pub(super) fn note_behind(&mut self, channel: ChannelId) {
        let win = self.windows.get(&WindowKey(channel));
        let whole = win.is_some_and(Window::vouches);
        self.read.set_behind(channel, !whole);
    }

    /// The reader saw `channel` up to `id` ([`ReadTracker::seen`]). Past a
    /// place where messages may be missing nothing counts as seen.
    pub fn seen(&mut self, channel: ChannelId, id: MessageId) -> Option<DeltaKind> {
        let id = match self.windows.get(&WindowKey(channel)).map(|w| w.coverage) {
            Some(Coverage::Through(whole)) => id.min(whole),
            Some(Coverage::Never) => return None,
            Some(Coverage::Whole) | None => id,
        };
        self.read.seen(channel, id)
    }

    /// The viewer marks `channel` as read (see [`crate::state::ReadTracker`]).
    pub fn mark_read(&mut self, channel: ChannelId) -> Option<DeltaKind> {
        self.read.mark(channel)
    }

    /// The viewer wrote `message` in `channel` ([`ReadTracker::wrote`]).
    pub fn wrote(&mut self, channel: ChannelId, message: MessageId) -> Option<DeltaKind> {
        self.read.wrote(channel, message)
    }

    /// A mark that could not be written goes back in the queue.
    pub fn requeue_mark(&mut self, channel: ChannelId, id: owncord_proto::MessageId) {
        self.read.requeue(channel, id);
    }

    /// See [`crate::state::ReadTracker::take_last_marks`].
    pub fn take_last_marks(&mut self) -> Vec<(ChannelId, owncord_proto::MessageId)> {
        self.read.take_last_marks()
    }

    /// `channel` is being marked unread: nothing in it is read until the
    /// reader comes back to it.
    pub fn hold_unread(&mut self, channel: ChannelId) {
        self.read.hold(channel);
    }

    /// The channel was not marked unread after all.
    pub fn release_unread(&mut self, channel: ChannelId) -> Vec<DeltaKind> {
        self.read.release(channel);
        self.read_sync()
    }

    /// `read_state`.
    pub fn apply_read_state(&mut self, r: &owncord_proto::payloads::ReadState) -> Vec<DeltaKind> {
        self.note_behind(r.channel_id);
        self.dms_uncounted.remove(&r.channel_id);
        self.read.read_state(r)
    }

    /// `mention_count`.
    pub fn apply_mention_count(&mut self, channel: ChannelId, count: u32) -> Vec<DeltaKind> {
        self.note_behind(channel);
        self.read.mention_count(channel, count)
    }

    /// `channel_activity`.
    pub fn apply_channel_activity(
        &mut self,
        entries: &[owncord_proto::payloads::ActivityEntry],
    ) -> Vec<DeltaKind> {
        for e in entries {
            self.note_behind(e.channel_id);
        }
        self.read.activity(entries)
    }

    /// When queued `mark_read`s may go out.
    pub fn next_mark_at(&self) -> Option<Instant> {
        self.read.next_mark_at()
    }

    /// The `mark_read`s due at `now`.
    pub fn take_marks(&mut self, now: Instant) -> Vec<(ChannelId, owncord_proto::MessageId)> {
        self.read.take_marks(now)
    }

    /// Whether the reader keeps `channel`'s counters at zero (it is read).
    pub fn is_reading(&self, channel: ChannelId) -> bool {
        self.read.is_reading(channel)
    }

    /// A channel's unread counters.
    pub fn unread(&self, channel: ChannelId) -> Option<crate::rows::UnreadRow> {
        self.read.get(channel)
    }
}
