//! What stands beside the main channel: the members, the thread, the moderation
//! center and the pop-outs.

use owncord_client::types::{ChannelId, SessionId};

use super::{Navigator, Popout};

impl Navigator {
    /// Whether the member list shows.
    pub fn members_open(&self) -> bool {
        self.members_aside.unwrap_or(self.members)
    }

    /// Whether the user wants the member list beside a chat: what is kept.
    pub(crate) fn members_wanted(&self) -> bool {
        self.members
    }

    /// Shows or hides the member list, for the moment while it is aside.
    /// Returns whether anything changed.
    pub fn show_members(&mut self, open: bool) -> bool {
        let shown = self.members_aside.as_mut().unwrap_or(&mut self.members);
        std::mem::replace(shown, open) != open
    }

    /// Shows or hides the member list (the top bar's member toggle).
    pub fn toggle_members(&mut self) {
        self.show_members(!self.members_open());
    }

    /// The member list steps aside for what wants its width, or comes back as
    /// the user left it. After J3vb/OwnCord (AGPL-3.0)
    /// `Client/src/features/members/memberColumn.ts` (`setCallView`). Returns
    /// whether anything changed.
    pub(crate) fn set_members_aside(&mut self, aside: bool) -> bool {
        if self.members_aside.is_some() == aside {
            return false;
        }
        self.members_aside = aside.then_some(false);
        true
    }

    /// Opens `thread` beside the chat, in place of the one there; an open
    /// pop-out closes. Returns whether anything changed.
    pub fn open_thread(&mut self, thread: ChannelId) -> bool {
        if self.main_channel().is_none() {
            return false;
        }
        let closed = self.close_popout();
        if self.thread == Some(thread) {
            return closed;
        }
        self.thread = Some(thread);
        // Nothing of it is read until its view says where it opened.
        self.thread_at_bottom = false;
        true
    }

    /// The thread open beside the chat.
    pub fn thread_panel(&self) -> Option<ChannelId> {
        self.thread
    }

    /// Closes the thread (its close button, Escape, the thread deleted).
    /// Returns whether one was open.
    pub fn close_thread(&mut self) -> bool {
        self.thread.take().is_some()
    }

    /// Closes what belongs to the main pane's channel, which it leaves.
    pub(super) fn leave_channel(&mut self) {
        self.popout = None;
        self.thread = None;
        self.moderation = false;
    }

    /// The main pane goes somewhere without the user (its channel went, its
    /// call moved or ended): the Moderation Center over it stays open.
    pub(super) fn behind_center<T>(&mut self, go: impl FnOnce(&mut Self) -> T) -> T {
        let center = std::mem::take(&mut self.moderation);
        let out = go(self);
        self.moderation = center;
        out
    }

    /// [`Self::open_channel`] for a channel the user did not pick: it opens
    /// behind the Moderation Center while that is open.
    pub fn open_behind(&mut self, session: SessionId, channel: ChannelId) -> bool {
        self.behind_center(|n| n.open_channel(session, channel))
    }

    /// Whether the Moderation Center of the shown session is open. It closes
    /// when the user takes the main pane anywhere.
    pub fn moderation_open(&self) -> bool {
        self.moderation
    }

    /// Opens the Moderation Center in place of the chat, or closes it (its
    /// button). Returns whether anything changed.
    pub fn toggle_moderation(&mut self) -> bool {
        if self.moderation {
            return self.close_moderation();
        }
        if self.session().is_none() {
            return false;
        }
        self.leave_channel();
        // The chat is gone until its view says where it opened again.
        self.main_at_bottom = false;
        self.moderation = true;
        true
    }

    /// Back to the chat. Returns whether the center was open.
    pub fn close_moderation(&mut self) -> bool {
        std::mem::take(&mut self.moderation)
    }

    /// Opens `popout` for the main pane's channel in place of another one,
    /// or closes it when it is open (its button). Returns whether anything
    /// changed.
    pub fn toggle_popout(&mut self, popout: Popout) -> bool {
        if self.popout.is_some_and(|(p, _)| p == popout) {
            return self.close_popout();
        }
        let Some(channel) = self.main_channel() else {
            return false;
        };
        self.popout = Some((popout, channel));
        true
    }

    /// The channel `popout` shows, while it is open.
    pub fn popout_channel(&self, popout: Popout) -> Option<ChannelId> {
        self.popout.filter(|(p, _)| *p == popout).map(|(_, c)| c)
    }

    /// Closes the open pop-out (Escape, its close button, a press beside
    /// it). Returns whether one was open.
    pub fn close_popout(&mut self) -> bool {
        self.popout.take().is_some()
    }
}
