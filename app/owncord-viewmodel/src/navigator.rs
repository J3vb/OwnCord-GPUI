//! `Navigator`, the single writer of navigation, and the `VisiblePanes` it
//! publishes (sections 4.7 and 10.2, D-31). Core derives focus, the thread
//! slot, read marking and notification suppression from `VisiblePanes`
//! alone, so this is the only place that decides what the user sees.

use std::collections::HashMap;

use owncord_client::types::{ChannelId, SessionId, VisiblePanes};

use crate::direct::tabs::DmTabs;
use crate::direct::view::DirectTab;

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

/// A pop-out of the main pane's channel (UI-80): it floats over the chat and
/// the member list. One is open at a time, and it closes when the main pane
/// leaves the channel it was opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Popout {
    /// The channel's pinned messages (UI-29).
    Pins,
    /// The channel's threads.
    Threads,
}

/// A conversation that went away while the user looked at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GonePlace {
    /// A channel: deleted, or no longer visible to the user.
    Channel,
    /// A 1:1 DM, closed on another device.
    Dm,
    /// A group DM the user is no longer in.
    Group,
}

mod asked;
mod connect;
mod direct;
mod panes;
mod settings;
mod sign_in;

pub use asked::OnScreen;
use connect::Wish;
pub use connect::{ComeBack, OnConnect};

/// How many places [`Navigator::recent`] keeps.
const RECENT: usize = 8;

/// Navigation state. Not a route: the panels and DM popups are fields
/// of their own (section 10.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Navigator {
    main: Route,
    /// The member list shows.
    members: bool,
    /// While the call wants its width: whether the user opened it for the
    /// moment.
    members_aside: Option<bool>,
    /// The thread beside the chat (UI-31), one of the main pane's channel.
    thread: Option<ChannelId>,
    /// The open pop-out and the channel it was opened for.
    popout: Option<(Popout, ChannelId)>,
    /// The Moderation Center stands in place of the chat.
    moderation: bool,
    /// Open DM tabs per session: switching servers keeps each one's tabs.
    dm_tabs: HashMap<SessionId, DmTabs>,
    /// The Direct panel's tab last chosen.
    direct_tab: DirectTab,
    open_dm: Option<ChannelId>,
    direct_open: bool,
    window_focused: bool,
    main_at_bottom: bool,
    dm_at_bottom: bool,
    thread_at_bottom: bool,
    published: Option<VisiblePanes>,
    settings: Option<crate::SettingsTab>,
    wish: Option<Wish>,
    /// See [`VisiblePanes::visit`].
    visit: u64,
    /// The channel each session showed last, to come back to.
    last_main: HashMap<SessionId, ChannelId>,
    /// The channels each session's main pane showed, the latest first.
    recent: HashMap<SessionId, Vec<ChannelId>>,
    /// The main pane shows a call without its chat.
    chat_hidden: bool,
    /// The channel each session's main pane left last.
    before: HashMap<SessionId, ChannelId>,
    /// The tab the settings window showed last.
    last_settings: crate::SettingsTab,
    /// The sign-in notice asked for the devices list.
    devices_requested: bool,
    profile_editor_requested: bool,
    settings_close_requested: bool,
    /// The user fills in the sign-in screen: a sign-in of the launch does
    /// not take it away.
    connect_in_use: bool,
    /// DMs the user is closing here: their going away is no news.
    closing: Vec<(SessionId, ChannelId)>,
    /// The open conversation that went away, until the shell says so.
    gone: Option<GonePlace>,
}

impl Default for Navigator {
    fn default() -> Self {
        Self {
            main: Route::Connect,
            members: true,
            members_aside: None,
            thread: None,
            popout: None,
            moderation: false,
            dm_tabs: HashMap::new(),
            direct_tab: DirectTab::default(),
            open_dm: None,
            direct_open: false,
            window_focused: false,
            main_at_bottom: true,
            dm_at_bottom: true,
            thread_at_bottom: false,
            published: None,
            settings: None,
            wish: None,
            visit: 0,
            last_main: HashMap::new(),
            recent: HashMap::new(),
            chat_hidden: false,
            before: HashMap::new(),
            last_settings: crate::SettingsTab::ALL[0],
            devices_requested: false,
            profile_editor_requested: false,
            settings_close_requested: false,
            connect_in_use: false,
            closing: Vec::new(),
            gone: None,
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

    /// The main pane's channel, unless the Moderation Center covers it.
    pub fn main_channel_shown(&self) -> Option<ChannelId> {
        self.main_channel().filter(|_| !self.moderation)
    }

    /// Whether the user looks at `channel` of `session`: in the main pane or
    /// the DM popup, with nothing over it.
    pub fn shows(&self, session: SessionId, channel: ChannelId) -> bool {
        self.session() == Some(session)
            && self.settings.is_none()
            && (self.main_channel_shown() == Some(channel) || self.open_dm == Some(channel))
    }

    /// Where the main pane of `session` has been, the latest first.
    #[must_use]
    pub fn recent(&self, session: SessionId) -> &[ChannelId] {
        self.recent.get(&session).map_or(&[], Vec::as_slice)
    }

    /// Shows the server of `session`: the channel it showed last, or none
    /// yet. Returns whether anything changed.
    pub fn open_server(&mut self, session: SessionId) -> bool {
        if self.session() == Some(session) {
            return false;
        }
        if let Some(channel) = self.last_main.get(&session).copied() {
            return self.open_channel(session, channel);
        }
        self.visit = self.visit.wrapping_add(1);
        self.close_dm_surfaces();
        self.main = Route::Server { session };
        self.leave_channel();
        self.main_at_bottom = true;
        true
    }

    /// Shows `channel` of `session` in the main pane. Nothing of a new
    /// conversation is read until its view says where it opened
    /// ([`Self::set_main_at_bottom`]). Returns whether anything changed.
    pub fn open_channel(&mut self, session: SessionId, channel: ChannelId) -> bool {
        let next = Route::Channel { session, channel };
        if self.main == next {
            return self.close_moderation();
        }
        if self.session() != Some(session) {
            self.visit = self.visit.wrapping_add(1);
            self.close_dm_surfaces();
        }
        self.last_main.insert(session, channel);
        let recent = self.recent.entry(session).or_default();
        recent.retain(|c| *c != channel);
        recent.insert(0, channel);
        recent.truncate(RECENT);
        // One conversation shows in one place: a DM moving to the main
        // pane leaves the popup.
        if self.open_dm == Some(channel) {
            self.open_dm = None;
        }
        if let Route::Channel { session, channel } = self.main {
            self.before.insert(session, channel);
        }
        self.main = next;
        self.chat_hidden = false;
        self.leave_channel();
        self.main_at_bottom = false;
        true
    }

    /// The call the main pane shows moved to `channel`: the pane goes along,
    /// and still knows where the user was before the call. Returns whether
    /// anything changed.
    pub fn move_call_view(&mut self, session: SessionId, channel: ChannelId) -> bool {
        let before = self.before.get(&session).copied();
        let changed = self.open_behind(session, channel);
        match before {
            Some(before) => self.before.insert(session, before),
            None => self.before.remove(&session),
        };
        changed
    }

    /// The call the main pane showed is over and has no chat: back to the
    /// channel before it.
    pub fn leave_call_view(&mut self) -> bool {
        let Some(session) = self.session() else {
            return false;
        };
        match self.before.get(&session).copied() {
            Some(before) => self.open_behind(session, before),
            None => {
                self.last_main.remove(&session);
                self.main = Route::Server { session };
                self.behind_center(Self::leave_channel);
                true
            }
        }
    }

    /// The call in `channel` is over and it has no chat, while the main pane
    /// shows another server: [`Self::open_server`] goes back to the channel
    /// from before the call.
    pub fn call_ended_elsewhere(&mut self, session: SessionId, channel: ChannelId) {
        if self.last_main.get(&session) == Some(&channel) {
            match self.before.get(&session).filter(|c| **c != channel) {
                Some(before) => self.last_main.insert(session, *before),
                None => self.last_main.remove(&session),
            };
        }
    }

    /// The user does not enter `channel` of `session`, which the main pane
    /// asks about: `to` shows instead, or the server view. Nothing leads
    /// back to it on its own. Returns whether anything changed.
    pub fn decline_channel(
        &mut self,
        session: SessionId,
        channel: ChannelId,
        to: Option<ChannelId>,
    ) -> bool {
        if self.main != (Route::Channel { session, channel }) {
            return false;
        }
        self.channel_removed(session, channel, GonePlace::Channel, false);
        self.gone = None;
        if let Some(to) = to {
            self.open_channel(session, to);
        }
        true
    }

    /// Whether the main pane shows a call without its chat: then nothing is
    /// being read there. Returns whether that changed.
    pub fn set_chat_hidden(&mut self, hidden: bool) -> bool {
        std::mem::replace(&mut self.chat_hidden, hidden) != hidden
    }

    /// `channel` of `session` is gone (deleted, or no longer visible): the
    /// main pane leaves it for the server view, and a DM tab of it closes.
    /// When it was open, or the user was in its call (`in_call`), and they
    /// did not close it, [`Self::take_gone`] answers `what` next. Returns
    /// whether anything changed.
    pub fn channel_removed(
        &mut self,
        session: SessionId,
        channel: ChannelId,
        what: GonePlace,
        in_call: bool,
    ) -> bool {
        let own = self.end_closing(session, channel);
        if let Some(recent) = self.recent.get_mut(&session) {
            recent.retain(|c| *c != channel);
        }
        if self.last_main.get(&session) == Some(&channel) {
            self.last_main.remove(&session);
        }
        let shown = self.session() == Some(session);
        let open = shown && [self.main_channel(), self.open_dm].contains(&Some(channel));
        let mut changed = !own && (open || in_call);
        if changed {
            self.gone = Some(what);
        }
        if shown && self.main_channel() == Some(channel) {
            self.main = Route::Server { session };
            self.behind_center(Self::leave_channel);
            self.main_at_bottom = !self.moderation;
            changed = true;
        }
        if self.before.get(&session) == Some(&channel) {
            self.before.remove(&session);
        }
        if let Some(t) = self.dm_tabs.get_mut(&session) {
            changed |= t.close(&[channel]);
        }
        if shown && self.open_dm == Some(channel) {
            self.open_dm = None;
            changed = true;
        }
        changed
    }

    /// The user closes or leaves the DM `channel` here.
    pub fn begin_closing(&mut self, session: SessionId, channel: ChannelId) {
        if !self.closing.contains(&(session, channel)) {
            self.closing.push((session, channel));
        }
    }

    /// The close of `channel` is over: it went away, or the server refused.
    /// Returns whether one was under way.
    pub fn end_closing(&mut self, session: SessionId, channel: ChannelId) -> bool {
        let before = self.closing.len();
        self.closing.retain(|c| *c != (session, channel));
        self.closing.len() != before
    }

    /// The open conversation that went away since the last call.
    pub fn take_gone(&mut self) -> Option<GonePlace> {
        self.gone.take()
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

    /// Whether the DM popup shows the newest messages.
    pub fn dm_at_bottom(&self) -> bool {
        self.dm_at_bottom
    }

    /// The window closed (to the tray) and its views with it: nothing is
    /// read until the views of the next one say what they show.
    pub fn window_closed(&mut self) -> bool {
        self.set_window_focused(false)
            | self.set_main_at_bottom(false)
            | self.set_dm_at_bottom(false)
            | self.set_thread_at_bottom(false)
    }

    /// The DM popup is (or stopped being) scrolled to the bottom.
    pub fn set_dm_at_bottom(&mut self, at_bottom: bool) -> bool {
        let changed = self.dm_at_bottom != at_bottom;
        self.dm_at_bottom = at_bottom;
        changed
    }

    /// The thread panel is (or stopped being) scrolled to the bottom.
    pub fn set_thread_at_bottom(&mut self, at_bottom: bool) -> bool {
        let changed = self.thread_at_bottom != at_bottom;
        self.thread_at_bottom = at_bottom;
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
            visit: self.visit,
            main_channel: self.main_channel_shown().filter(|_| !self.chat_hidden),
            thread: self.thread_panel(),
            open_dm: self.open_dm,
            window_focused: self.window_focused,
            // The settings window covers the channel: nothing is being read.
            main_at_bottom: self.main_at_bottom
                && self.main_channel().is_some()
                && !self.chat_hidden
                && self.settings.is_none(),
            dm_at_bottom: self.dm_at_bottom && self.open_dm.is_some() && self.settings.is_none(),
            thread_at_bottom: self.thread_at_bottom
                && self.thread_panel().is_some()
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
mod tests;
