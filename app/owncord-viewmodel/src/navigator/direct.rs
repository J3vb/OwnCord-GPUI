//! Direct messages: the open tabs, the popup and its size, and the Direct panel's tab.

use owncord_client::types::{ChannelId, SessionId};

use super::Navigator;
use crate::direct::tabs::DmTabs;
use crate::direct::view::DirectTab;

impl Navigator {
    /// The open DM tabs of the shown session, newest first.
    pub fn dm_tabs(&self) -> &[ChannelId] {
        self.session()
            .and_then(|s| self.dm_tabs.get(&s))
            .map_or(&[], DmTabs::ids)
    }

    /// Takes over the tabs `session`'s server had at the last run. Returns
    /// whether anything changed.
    pub fn restore_dm_tabs(&mut self, session: SessionId, saved: &[ChannelId]) -> bool {
        self.dm_tabs.entry(session).or_default().restore(saved)
    }

    /// The tabs to save, per session that took over its saved ones.
    pub fn dm_tabs_to_save(&self) -> impl Iterator<Item = (SessionId, &[ChannelId])> {
        let restored = self.dm_tabs.iter().filter(|(_, t)| t.restored());
        restored.map(|(session, t)| (*session, t.ids()))
    }

    /// The shown session's tabs that fit in `fit` places and the ones
    /// behind the "+N" button.
    pub fn dm_tab_split(&self, fit: usize) -> (&[ChannelId], &[ChannelId]) {
        self.session()
            .and_then(|s| self.dm_tabs.get(&s))
            .map_or((&[], &[]), |t| t.split(fit))
    }

    /// The DM shown in the popup (expanded); `None` when every tab is
    /// minimised.
    pub fn open_dm(&self) -> Option<ChannelId> {
        self.open_dm
    }

    /// Whether the Direct popup is open.
    pub fn direct_open(&self) -> bool {
        self.direct_open
    }

    /// The popup and the Direct panel close (another server, sign-out);
    /// the tabs stay with their session.
    pub(super) fn close_dm_surfaces(&mut self) {
        self.open_dm = None;
        self.direct_open = false;
    }

    /// Opens `channel` in the DM popup, at the bottom, giving it a tab (a
    /// pick in the Direct panel or a DM's "Message" action). The Direct
    /// panel closes. Returns whether anything changed.
    pub fn open_dm_popup(&mut self, channel: ChannelId) -> bool {
        let Some(session) = self.session() else {
            return false;
        };
        let tab = self.dm_tabs.entry(session).or_default().open(channel);
        let shown = self.show_popup(channel);
        tab | shown
    }

    /// A click on `channel`'s tab: shows its popup, or minimises it when
    /// it is the one shown.
    pub fn click_dm_tab(&mut self, channel: ChannelId) -> bool {
        if !self.dm_tabs().contains(&channel) {
            return false;
        }
        if self.open_dm == Some(channel) {
            return self.minimise_dm();
        }
        self.show_popup(channel)
    }

    /// A pick in the "+N" menu: the tab becomes the newest, so it swaps
    /// into the row, and its popup shows.
    pub fn pick_hidden_dm_tab(&mut self, channel: ChannelId) -> bool {
        let Some(t) = self.session().and_then(|s| self.dm_tabs.get_mut(&s)) else {
            return false;
        };
        if !t.contains(channel) {
            return false;
        }
        let moved = t.promote(channel);
        let shown = self.show_popup(channel);
        moved | shown
    }

    fn show_popup(&mut self, channel: ChannelId) -> bool {
        // A DM the main pane shows already is not shown twice; it comes back
        // from behind the Moderation Center.
        if self.main_channel() == Some(channel) {
            return self.close_moderation();
        }
        let changed = self.open_dm != Some(channel) || self.direct_open;
        if self.open_dm != Some(channel) {
            // As the main pane: its view says when it is read.
            self.dm_at_bottom = false;
        }
        self.open_dm = Some(channel);
        self.direct_open = false;
        changed
    }

    /// Minimises the popup (Esc, a click away, its "-" button); the tab
    /// stays.
    pub fn minimise_dm(&mut self) -> bool {
        self.open_dm.take().is_some()
    }

    /// Closes the tabs of `channels` (a tab's x, "Close these tabs"); the
    /// conversations stay in the Direct panel.
    pub fn close_dm_tabs(&mut self, channels: &[ChannelId]) -> bool {
        let Some(t) = self.session().and_then(|s| self.dm_tabs.get_mut(&s)) else {
            return false;
        };
        let mut changed = t.close(channels);
        if self.open_dm.is_some_and(|c| channels.contains(&c)) {
            self.open_dm = None;
            changed = true;
        }
        changed
    }

    /// The popup's "Open in the main chat": the DM moves to the main pane
    /// and the popup minimises; its tab stays.
    pub fn move_dm_to_main(&mut self, channel: ChannelId) -> bool {
        let Some(session) = self.session() else {
            return false;
        };
        let popup = if self.open_dm == Some(channel) {
            self.minimise_dm()
        } else {
            false
        };
        self.open_channel(session, channel) | popup
    }

    /// The DM list of `session` changed (each DM with its unread plus
    /// mentions): a DM whose count rose gets its tab back, and a DM that
    /// left the list loses its tab and its popup.
    pub fn observe_dms(&mut self, session: SessionId, list: &[(ChannelId, u32)]) -> bool {
        let mut changed = self.dm_tabs.entry(session).or_default().observe(list);
        if self.session() == Some(session)
            && let Some(c) = self.open_dm
            && !list.iter().any(|(id, _)| *id == c)
        {
            self.open_dm = None;
            changed = true;
        }
        changed
    }

    /// The size the user gave the DM popup of the shown session, in whole
    /// pixels; `None` while it has the default.
    pub fn dm_popup_size(&self) -> Option<(u32, u32)> {
        self.session().and_then(|s| self.dm_view.popup_size(s))
    }

    /// Remembers the DM popup's size on the shown session (`None` resets
    /// it). Kept for the app run, not saved. Returns whether it changed.
    pub fn set_dm_popup_size(&mut self, size: Option<(u32, u32)>) -> bool {
        self.session()
            .is_some_and(|s| self.dm_view.set_popup_size(s, size))
    }

    /// The Direct panel's tab: the last one chosen.
    pub fn direct_tab(&self) -> DirectTab {
        self.dm_view.direct_tab()
    }

    /// Chooses the Direct panel's tab. Returns whether it changed.
    pub fn set_direct_tab(&mut self, tab: DirectTab) -> bool {
        self.dm_view.set_direct_tab(tab)
    }

    /// Opens or closes the Direct popup.
    pub fn toggle_direct(&mut self) {
        self.direct_open = !self.direct_open;
    }
}
