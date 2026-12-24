//! Conversations that were asked for and took a moment to come.

use owncord_client::types::ChannelId;

use super::Navigator;

/// The conversations on screen at one moment ([`Navigator::on_screen`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OnScreen {
    /// The main pane's.
    main: Option<ChannelId>,
    /// The DM popup's.
    dm: Option<ChannelId>,
    /// The thread beside the chat.
    thread: Option<ChannelId>,
}

impl Navigator {
    /// The conversations on screen now.
    pub fn on_screen(&self) -> OnScreen {
        OnScreen {
            main: self.main_channel(),
            dm: self.open_dm,
            thread: self.thread,
        }
    }

    /// Whether the user opened another conversation since `then`, or left
    /// the main pane's. Folding the popup or closing a thread is going
    /// nowhere.
    pub fn moved_on(&self, then: OnScreen) -> bool {
        let now = self.on_screen();
        let opened = |now: Option<ChannelId>, then| now.is_some() && now != then;
        now.main != then.main || opened(now.dm, then.dm) || opened(now.thread, then.thread)
    }

    /// Shows a DM that was asked for while `then` was on screen and took a
    /// moment to come: as [`Self::open_dm_popup`], but whoever moved on
    /// meanwhile keeps what they opened, and the DM gets its tab. Returns
    /// whether anything changed.
    pub fn show_asked_dm(&mut self, channel: ChannelId, then: OnScreen) -> bool {
        if self.moved_on(then) {
            return self.add_dm_tab(channel);
        }
        self.open_dm_popup(channel)
    }

    /// Gives `channel` a tab and shows nothing. Returns whether anything
    /// changed.
    pub fn add_dm_tab(&mut self, channel: ChannelId) -> bool {
        let Some(session) = self.session() else {
            return false;
        };
        self.dm_tabs.entry(session).or_default().open(channel)
    }
}
