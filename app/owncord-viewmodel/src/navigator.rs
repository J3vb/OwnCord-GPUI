//! `Navigator`, the single writer of navigation, and the `VisiblePanes` it
//! publishes (sections 4.7 and 10.2, D-31). Core derives focus, the thread
//! slot, read marking and notification suppression from `VisiblePanes`
//! alone, so this is the only place that decides what the user sees.

use owncord_client::types::{ChannelId, SessionId, VisiblePanes};

/// What the main pane shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Route {
    /// Sign-in and server choice.
    #[default]
    Connect,
    /// A live session before a channel is chosen (its channel list has
    /// not arrived yet).
    Server {
        /// The session.
        session: SessionId,
    },
    /// A channel of a live session.
    Channel {
        /// The session (one per signed-in server and account).
        session: SessionId,
        /// The channel.
        channel: ChannelId,
    },
}

/// Which destination renders a route (section 10.2): the shell looks the
/// kind up in its registry and never names a feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RouteKind {
    /// The sign-in screen.
    Connect,
    /// The server shell (channel tree, main pane, member list).
    Server,
    /// The settings window, drawn over the route's view while open
    /// (UI-15); not a main route of its own.
    Settings,
}

impl Route {
    /// The destination that renders this route.
    pub fn kind(self) -> RouteKind {
        match self {
            Self::Connect => RouteKind::Connect,
            Self::Server { .. } | Self::Channel { .. } => RouteKind::Server,
        }
    }
}

/// What the right panel shows (members by default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidePanel {
    /// The member list.
    #[default]
    Members,
}

/// Navigation state. Not a route: the side panel and DM popups are fields
/// of their own (section 10.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Navigator {
    main: Route,
    side_panel: Option<SidePanel>,
    dm_tabs: Vec<ChannelId>,
    open_dm: Option<ChannelId>,
    direct_open: bool,
    window_focused: bool,
    main_at_bottom: bool,
    published: Option<VisiblePanes>,
    settings: Option<crate::SettingsTab>,
}

impl Default for Navigator {
    fn default() -> Self {
        Self {
            main: Route::Connect,
            side_panel: Some(SidePanel::Members),
            dm_tabs: Vec::new(),
            open_dm: None,
            direct_open: false,
            window_focused: false,
            main_at_bottom: true,
            published: None,
            settings: None,
        }
    }
}

impl Navigator {
    /// The start state: the connect screen, the member list on.
    pub fn new() -> Self {
        Self::default()
    }

    /// The main route.
    pub fn main(&self) -> Route {
        self.main
    }

    /// The right panel, `None` when hidden.
    pub fn side_panel(&self) -> Option<SidePanel> {
        self.side_panel
    }

    /// Open DM tabs, bottom right.
    pub fn dm_tabs(&self) -> &[ChannelId] {
        &self.dm_tabs
    }

    /// The DM conversation popup.
    pub fn open_dm(&self) -> Option<ChannelId> {
        self.open_dm
    }

    /// Whether the Direct popup is open.
    pub fn direct_open(&self) -> bool {
        self.direct_open
    }

    /// The session the main route belongs to.
    pub fn session(&self) -> Option<SessionId> {
        match self.main {
            Route::Server { session } | Route::Channel { session, .. } => Some(session),
            Route::Connect => None,
        }
    }

    /// The main pane's channel.
    pub fn main_channel(&self) -> Option<ChannelId> {
        match self.main {
            Route::Channel { channel, .. } => Some(channel),
            Route::Server { .. } | Route::Connect => None,
        }
    }

    /// Shows the server of `session` before a channel is chosen. Returns
    /// whether anything changed.
    pub fn open_server(&mut self, session: SessionId) -> bool {
        if self.session() == Some(session) {
            return false;
        }
        self.dm_tabs.clear();
        self.open_dm = None;
        self.direct_open = false;
        self.main = Route::Server { session };
        self.main_at_bottom = true;
        true
    }

    /// Shows `channel` of `session` in the main pane; a new conversation
    /// opens scrolled to the bottom. Returns whether anything changed.
    pub fn open_channel(&mut self, session: SessionId, channel: ChannelId) -> bool {
        let next = Route::Channel { session, channel };
        if self.main == next {
            return false;
        }
        if self.session() != Some(session) {
            self.dm_tabs.clear();
            self.open_dm = None;
            self.direct_open = false;
        }
        self.main = next;
        self.main_at_bottom = true;
        true
    }

    /// `channel` of `session` is gone (deleted, or no longer visible): the
    /// main pane leaves it for the server view, and a DM tab of it closes.
    /// Returns whether anything changed.
    pub fn channel_removed(&mut self, session: SessionId, channel: ChannelId) -> bool {
        if self.session() != Some(session) {
            return false;
        }
        let mut changed = false;
        if self.main_channel() == Some(channel) {
            self.main = Route::Server { session };
            self.main_at_bottom = true;
            changed = true;
        }
        let tabs = self.dm_tabs.len();
        self.dm_tabs.retain(|c| *c != channel);
        changed |= self.dm_tabs.len() != tabs;
        if self.open_dm == Some(channel) {
            self.open_dm = None;
            changed = true;
        }
        changed
    }

    /// The settings window's tab, `None` when it is closed.
    pub fn settings(&self) -> Option<crate::SettingsTab> {
        self.settings
    }

    /// Opens the settings window on `tab`, or moves it there. Returns
    /// whether anything changed.
    pub fn open_settings(&mut self, tab: crate::SettingsTab) -> bool {
        let changed = self.settings != Some(tab);
        self.settings = Some(tab);
        changed
    }

    /// Closes the settings window. Returns whether it was open.
    pub fn close_settings(&mut self) -> bool {
        self.settings.take().is_some()
    }

    /// Back to the connect screen (sign-out, session ended); the settings
    /// window closes with the session.
    pub fn show_connect(&mut self) -> bool {
        if self.main == Route::Connect {
            return false;
        }
        self.settings = None;
        self.main = Route::Connect;
        self.dm_tabs.clear();
        self.open_dm = None;
        self.direct_open = false;
        true
    }

    /// Shows or hides the right panel (the top bar's member toggle).
    pub fn toggle_side_panel(&mut self) {
        self.side_panel = match self.side_panel {
            Some(_) => None,
            None => Some(SidePanel::Members),
        };
    }

    /// Opens or closes the Direct popup.
    pub fn toggle_direct(&mut self) {
        self.direct_open = !self.direct_open;
    }

    /// Whether the window has keyboard focus.
    pub fn window_focused(&self) -> bool {
        self.window_focused
    }

    /// Whether the main pane shows the newest messages.
    pub fn main_at_bottom(&self) -> bool {
        self.main_at_bottom
    }

    /// The window gained or lost keyboard focus.
    pub fn set_window_focused(&mut self, focused: bool) -> bool {
        let changed = self.window_focused != focused;
        self.window_focused = focused;
        changed
    }

    /// The main pane is (or stopped being) scrolled to the bottom.
    pub fn set_main_at_bottom(&mut self, at_bottom: bool) -> bool {
        let changed = self.main_at_bottom != at_bottom;
        self.main_at_bottom = at_bottom;
        changed
    }

    /// What the user sees, derived from the state above.
    pub fn visible_panes(&self) -> VisiblePanes {
        VisiblePanes {
            session_id: self.session(),
            main_channel: self.main_channel(),
            thread: None,
            open_dm: self.open_dm,
            window_focused: self.window_focused,
            // The settings window covers the channel: nothing is being read.
            main_at_bottom: self.main_at_bottom
                && self.main_channel().is_some()
                && self.settings.is_none(),
        }
    }

    /// The panes to publish, when they differ from the last published
    /// value (latest wins; publishing equal panes again is never needed).
    pub fn take_publish(&mut self) -> Option<VisiblePanes> {
        let now = self.visible_panes();
        if self.published == Some(now) {
            return None;
        }
        self.published = Some(now);
        Some(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: u64) -> SessionId {
        SessionId::new(n).unwrap()
    }
    fn c(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }

    #[test]
    fn focus_and_bottom_are_readable() {
        let mut n = Navigator::new();
        assert!(!n.window_focused() && n.main_at_bottom());
        n.set_window_focused(true);
        n.set_main_at_bottom(false);
        assert!(n.window_focused() && !n.main_at_bottom());
    }

    #[test]
    fn panes_follow_the_main_route() {
        let mut n = Navigator::new();
        assert_eq!(n.visible_panes(), VisiblePanes::default());
        assert_eq!(n.take_publish(), Some(VisiblePanes::default()));
        assert_eq!(n.take_publish(), None, "unchanged panes are not published");

        assert!(n.open_channel(s(1), c(5)));
        assert!(!n.open_channel(s(1), c(5)));
        n.set_window_focused(true);
        let p = n.take_publish().unwrap();
        assert_eq!(p.session_id, Some(s(1)));
        assert_eq!(p.main_channel, Some(c(5)));
        assert!(p.window_focused && p.main_at_bottom);
        assert_eq!(p.thread, None);

        // Scrolling up stops read marking; it is one publish.
        assert!(n.set_main_at_bottom(false));
        assert!(!n.take_publish().unwrap().main_at_bottom);
        // A new channel opens at the bottom.
        n.open_channel(s(1), c(6));
        let p = n.take_publish().unwrap();
        assert_eq!(p.main_channel, Some(c(6)));
        assert!(p.main_at_bottom);
    }

    #[test]
    fn connect_screen_and_toggles_publish_no_channel() {
        let mut n = Navigator::new();
        n.open_channel(s(1), c(5));
        n.toggle_direct();
        assert!(n.direct_open());
        // Panels do not change what core derives.
        let before = n.visible_panes();
        n.toggle_side_panel();
        assert_eq!(n.side_panel(), None);
        assert_eq!(n.visible_panes(), before);
        assert!(n.show_connect());
        assert!(!n.direct_open());
        let p = n.visible_panes();
        assert_eq!(
            (p.session_id, p.main_channel, p.main_at_bottom),
            (None, None, false)
        );
        // Another session's channel drops the DM state of the first.
        n.open_channel(s(1), c(5));
        n.toggle_direct();
        n.open_channel(s(2), c(1));
        assert!(!n.direct_open());
    }

    #[test]
    fn a_server_without_a_channel_publishes_the_session_only() {
        let mut n = Navigator::new();
        assert_eq!(n.main().kind(), RouteKind::Connect);
        assert!(n.open_server(s(1)));
        assert!(!n.open_server(s(1)), "the same session is no change");
        assert_eq!(n.main().kind(), RouteKind::Server);
        let p = n.visible_panes();
        assert_eq!((p.session_id, p.main_channel), (Some(s(1)), None));
        assert!(!p.main_at_bottom, "no conversation, nothing to mark read");
        assert!(n.open_channel(s(1), c(3)));
        assert_eq!(n.main().kind(), RouteKind::Server);
        // Opening the server again does not drop the open channel.
        assert!(!n.open_server(s(1)));
        assert_eq!(n.main_channel(), Some(c(3)));
    }

    #[test]
    fn the_settings_window_opens_moves_and_closes_with_the_session() {
        use crate::SettingsTab;
        let mut n = Navigator::new();
        assert!(n.open_server(SessionId::new(1).unwrap()));
        assert!(n.open_settings(SettingsTab::VoiceVideo));
        assert!(!n.open_settings(SettingsTab::VoiceVideo));
        assert!(n.open_settings(SettingsTab::About));
        assert_eq!(n.settings(), Some(SettingsTab::About));
        assert!(n.close_settings());
        assert!(!n.close_settings());
        n.open_settings(SettingsTab::About);
        assert!(n.show_connect());
        assert_eq!(n.settings(), None);
    }

    /// Nothing behind the settings window counts as read; closing it
    /// publishes the channel as read again.
    #[test]
    fn the_settings_window_stops_read_marks_until_it_closes() {
        use crate::SettingsTab;
        let mut n = Navigator::new();
        n.open_channel(s(1), c(5));
        n.set_window_focused(true);
        n.set_main_at_bottom(true);
        assert!(n.take_publish().unwrap().main_at_bottom);
        n.open_settings(SettingsTab::About);
        assert!(!n.take_publish().unwrap().main_at_bottom);
        n.close_settings();
        assert!(n.take_publish().unwrap().main_at_bottom);
    }
}
