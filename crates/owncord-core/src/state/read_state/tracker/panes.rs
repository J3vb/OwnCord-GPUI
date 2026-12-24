//! What is being read: the conversations at the end of a pane, less the ones
//! the reader marked unread and has not left since.

use super::ReadTracker;
use owncord_proto::ChannelId;

/// Which panes are on screen, as far as read state cares.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReadPanes {
    /// The conversations being read, while the window is focused: the main
    /// pane's channel, the DM popup's and the open thread, each when it is
    /// at the bottom.
    pub reading: [Option<ChannelId>; 3],
    /// Channels with a live subscription (main, thread, DM popup): their own
    /// `chat_message`s count, so `channel_activity` for them is ignored.
    pub live: [Option<ChannelId>; 3],
}

impl ReadPanes {
    pub(super) fn is_reading(&self, c: ChannelId) -> bool {
        self.reading.contains(&Some(c))
    }

    pub(super) fn is_live(&self, c: ChannelId) -> bool {
        self.live.contains(&Some(c))
    }
}

impl ReadTracker {
    /// New panes; [`Self::sync`] then reads the channel being read.
    pub fn set_panes(&mut self, panes: ReadPanes) {
        self.panes = panes;
        self.held.retain(|c, away| {
            *away |= !panes.is_reading(*c);
            panes.is_live(*c)
        });
    }

    /// `channel`, on screen, is being marked unread: until the hold ends
    /// nothing in it is read, and a mark not sent yet is dropped.
    pub fn hold(&mut self, channel: ChannelId) {
        self.queued.remove(&channel);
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
    }

    /// The conversations being read (main pane, DM popup, thread).
    pub fn reading(&self) -> impl Iterator<Item = ChannelId> + '_ {
        let on_screen = self.panes.reading.iter().flatten().copied();
        on_screen.filter(|c| !self.held.contains_key(c))
    }

    /// Whether `channel` is being read.
    pub fn is_reading(&self, channel: ChannelId) -> bool {
        self.panes.is_reading(channel) && !self.held.contains_key(&channel)
    }
}
