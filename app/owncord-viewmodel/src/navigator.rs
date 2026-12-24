//! `Navigator`, the single writer of navigation, and the `VisiblePanes` it
//! publishes (sections 4.7 and 10.2, D-31). Core derives focus, the thread
//! slot, read marking and notification suppression from `VisiblePanes`
//! alone, so this is the only place that decides what the user sees.

mod asked;
mod sign_in;

use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::platform::deep_link::InviteInput;
use owncord_client::types::{ChannelId, SessionId, UserId, VisiblePanes};

use crate::dm_tabs::DmTabs;
use crate::dm_view::{DirectTab, DmView};

pub use asked::OnScreen;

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

/// How many places [`Navigator::recent`] keeps.
const RECENT: usize = 8;

/// Navigation state. Not a route: the panels and DM popups are fields
/// of their own (section 10.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Navigator {
    main: Route,
    /// The member list shows.
    members: bool,
    /// The thread beside the chat (UI-31), one of the main pane's channel.
    thread: Option<ChannelId>,
    /// The open pop-out and the channel it was opened for.
    popout: Option<(Popout, ChannelId)>,
    /// The Moderation Center stands in place of the chat.
    moderation: bool,
    /// Open DM tabs per session: switching servers keeps each one's tabs.
    dm_tabs: HashMap<SessionId, DmTabs>,
    /// The popup's size per session and the Direct panel's tab.
    dm_view: DmView,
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
    settings_close_requested: bool,
    /// The user fills in the sign-in screen: a sign-in of the launch does
    /// not take it away.
    connect_in_use: bool,
    /// DMs the user is closing here: their going away is no news.
    closing: Vec<(SessionId, ChannelId)>,
    /// The open conversation that went away, until the shell says so.
    gone: Option<GonePlace>,
}

/// What the sign-in screen does as soon as it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnConnect {
    /// Signs in to a saved server.
    SignIn(ComeBack),
    /// Opens the Add Server dialog.
    AddServer,
    /// Takes an invite: the register dialog, filled in.
    Invite(InviteInput),
}

/// An [`OnConnect`] and the session that has to end first, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Wish {
    after: Option<SessionId>,
    to: OnConnect,
}

/// A server to sign in to again once its session is closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComeBack {
    /// The server's key.
    pub server: Arc<str>,
    /// The account that was signed in, when known.
    pub user: Option<UserId>,
}

impl Default for Navigator {
    fn default() -> Self {
        Self {
            main: Route::Connect,
            members: true,
            thread: None,
            popout: None,
            moderation: false,
            dm_tabs: HashMap::new(),
            dm_view: DmView::default(),
            open_dm: None,
            direct_open: false,
            window_focused: false,
            main_at_bottom: true,
            dm_at_bottom: true,
            thread_at_bottom: true,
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
        self.channel_removed(session, channel, GonePlace::Channel);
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
    /// When it was open and the user did not close it, [`Self::take_gone`]
    /// answers `what` next. Returns whether anything changed.
    pub fn channel_removed(
        &mut self,
        session: SessionId,
        channel: ChannelId,
        what: GonePlace,
    ) -> bool {
        let own = self.end_closing(session, channel);
        if let Some(recent) = self.recent.get_mut(&session) {
            recent.retain(|c| *c != channel);
        }
        if self.last_main.get(&session) == Some(&channel) {
            self.last_main.remove(&session);
        }
        let shown = self.session() == Some(session);
        let mut changed = false;
        if shown && !own && [self.main_channel(), self.open_dm].contains(&Some(channel)) {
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

    /// The settings window's tab, `None` when it is closed.
    pub fn settings(&self) -> Option<crate::SettingsTab> {
        self.settings
    }

    /// Opens the settings window on `tab`, or moves it there. Returns
    /// whether anything changed.
    pub fn open_settings(&mut self, tab: crate::SettingsTab) -> bool {
        let changed = self.settings != Some(tab);
        self.settings = Some(tab);
        self.last_settings = tab;
        changed
    }

    /// Opens the settings window on the tab it showed last (the first one
    /// at the start). Returns whether anything changed.
    pub fn reopen_settings(&mut self) -> bool {
        self.settings.is_none() && self.open_settings(self.last_settings)
    }

    /// The Account tab, once it shows, opens its devices list.
    pub fn request_devices(&mut self) {
        self.devices_requested = true;
    }

    /// Whether the devices list was asked for since the last call.
    pub fn take_devices_request(&mut self) -> bool {
        std::mem::take(&mut self.devices_requested)
    }

    /// Closes the settings window. Returns whether it was open.
    pub fn close_settings(&mut self) -> bool {
        self.settings_close_requested = false;
        self.settings.take().is_some()
    }

    /// Asks the settings window to close as its X does, which asks first
    /// when something would be lost. Returns whether it is open.
    pub fn request_close_settings(&mut self) -> bool {
        self.settings_close_requested = self.settings.is_some();
        self.settings_close_requested
    }

    /// Whether a close was asked for since the last call.
    pub fn take_close_request(&mut self) -> bool {
        std::mem::take(&mut self.settings_close_requested)
    }

    /// Back to the connect screen (sign-out, session ended); the settings
    /// window closes with the session.
    pub fn show_connect(&mut self) -> bool {
        if self.main == Route::Connect {
            return false;
        }
        self.settings = None;
        self.connect_in_use = false;
        self.main = Route::Connect;
        self.leave_channel();
        self.close_dm_surfaces();
        true
    }

    /// `session` ended: its DM tabs go.
    pub fn session_ended(&mut self, session: SessionId) -> bool {
        self.dm_view.forget(session);
        if let Some(wish) = &mut self.wish {
            wish.after = wish.after.filter(|s| *s != session);
        }
        self.last_main.remove(&session);
        self.recent.remove(&session);
        self.before.remove(&session);
        self.closing.retain(|c| c.0 != session);
        let had = self
            .dm_tabs
            .remove(&session)
            .is_some_and(|t| !t.ids().is_empty());
        if self.session() == Some(session) {
            return self.show_connect() || had;
        }
        had
    }

    /// The popup and the Direct panel close (another server, sign-out);
    /// the tabs stay with their session.
    fn close_dm_surfaces(&mut self) {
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

    /// Whether the member list shows.
    pub fn members_open(&self) -> bool {
        self.members
    }

    /// Shows or hides the member list. Returns whether anything changed.
    pub fn show_members(&mut self, open: bool) -> bool {
        let changed = self.members != open;
        self.members = open;
        changed
    }

    /// Shows or hides the member list (the top bar's member toggle).
    pub fn toggle_members(&mut self) {
        self.members = !self.members;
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
        self.thread_at_bottom = true;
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
    fn leave_channel(&mut self) {
        self.popout = None;
        self.thread = None;
        self.moderation = false;
    }

    /// The main pane goes somewhere without the user (its channel went, its
    /// call moved or ended): the Moderation Center over it stays open.
    fn behind_center<T>(&mut self, go: impl FnOnce(&mut Self) -> T) -> T {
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

    /// The next window may have the focus before its views say what they
    /// show: nothing counts as read until then.
    #[test]
    fn a_closed_window_reads_nothing_when_the_next_one_opens() {
        let mut n = Navigator::new();
        n.open_channel(s(1), c(5));
        n.set_window_focused(true);
        n.set_main_at_bottom(true);
        assert!(n.visible_panes().main_at_bottom);
        assert!(n.window_closed());
        assert!(!n.window_closed(), "nothing left to change");
        n.set_window_focused(true);
        assert!(!n.visible_panes().main_at_bottom);
    }

    #[test]
    fn closing_a_server_drops_only_the_wish_for_it() {
        let mut n = Navigator::new();
        n.go_to_connect(OnConnect::AddServer);
        n.stay_away(s(1));
        assert_eq!(n.take_on_connect(), Some(OnConnect::AddServer));
        let to = ComeBack {
            server: "home".into(),
            user: None,
        };
        n.come_back_to(s(1), to);
        n.stay_away(s(1));
        n.session_ended(s(1));
        assert_eq!(n.take_on_connect(), None);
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
        assert!(p.window_focused && !p.main_at_bottom);
        assert_eq!(p.thread, None);

        // Its view says where it opened; scrolling is one publish.
        assert!(n.set_main_at_bottom(true));
        assert!(n.take_publish().unwrap().main_at_bottom);
        // Nothing of the next channel is read before its view says so.
        n.open_channel(s(1), c(6));
        let p = n.take_publish().unwrap();
        assert_eq!(p.main_channel, Some(c(6)));
        assert!(!p.main_at_bottom);
    }

    #[test]
    fn connect_screen_and_toggles_publish_no_channel() {
        let mut n = Navigator::new();
        n.open_channel(s(1), c(5));
        n.toggle_direct();
        assert!(n.direct_open());
        // Panels do not change what core derives.
        let before = n.visible_panes();
        n.toggle_members();
        assert!(!n.members_open());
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
    fn the_moderation_center_reads_nothing_and_closes_on_any_move() {
        let mut n = Navigator::new();
        assert!(!n.toggle_moderation(), "no server");
        n.open_channel(s(1), c(1));
        n.set_main_at_bottom(true);
        n.open_thread(c(9));
        assert!(n.toggle_moderation() && n.moderation_open());
        assert_eq!(n.thread_panel(), None);
        let seen = n.visible_panes();
        assert_eq!((seen.main_channel, seen.main_at_bottom), (None, false));
        assert_eq!(n.main_channel(), Some(c(1)), "to come back to");
        assert!(n.toggle_moderation(), "a second press closes it");
        assert_eq!(n.visible_panes().main_channel, Some(c(1)));
        for go in [
            |n: &mut Navigator| n.open_channel(s(1), c(1)),
            |n: &mut Navigator| n.open_channel(s(1), c(2)),
            |n: &mut Navigator| n.open_server(s(2)),
            |n: &mut Navigator| n.show_connect(),
        ] {
            n.open_channel(s(1), c(1));
            n.toggle_moderation();
            assert!(go(&mut n) && !n.moderation_open());
        }
        // A DM the center covers comes back instead of a popup of it.
        n.open_channel(s(1), c(1));
        n.toggle_moderation();
        assert!(n.open_dm_popup(c(1)) && !n.moderation_open());
        assert_eq!(n.open_dm(), None);
    }

    /// Edge case: the channel behind the center goes, or its call moves or
    /// ends, while the user writes a note.
    #[test]
    fn the_moderation_center_stays_when_the_place_behind_it_changes() {
        for (go, after) in [
            (
                (|n| n.channel_removed(s(1), c(2), GonePlace::Channel))
                    as fn(&mut Navigator) -> bool,
                None,
            ),
            (|n| n.move_call_view(s(1), c(3)), Some(c(3))),
            (Navigator::leave_call_view, Some(c(1))),
        ] {
            let mut n = Navigator::new();
            n.open_channel(s(1), c(1));
            n.open_channel(s(1), c(2));
            n.toggle_moderation();
            assert!(go(&mut n) && n.moderation_open());
            assert_eq!(n.main_channel(), after);
            assert!(n.open_behind(s(1), c(4)) && n.moderation_open());
            let seen = n.visible_panes();
            assert_eq!((seen.main_channel, seen.main_at_bottom), (None, false));
            n.close_moderation();
            assert_eq!(n.visible_panes().main_channel, Some(c(4)));
        }
    }

    #[test]
    fn a_popout_leaves_the_members_and_closes_with_its_channel() {
        let mut n = Navigator::new();
        assert!(!n.toggle_popout(Popout::Pins), "no channel open");
        n.open_channel(s(1), c(1));
        assert!(n.toggle_popout(Popout::Pins));
        assert_eq!(n.popout_channel(Popout::Pins), Some(c(1)));
        assert!(n.members_open(), "it floats over them");
        assert!(n.toggle_popout(Popout::Pins), "a second press closes it");
        assert_eq!(n.popout_channel(Popout::Pins), None);

        n.toggle_popout(Popout::Pins);
        n.open_channel(s(1), c(2));
        assert!(!n.close_popout(), "its channel was left");
    }

    #[test]
    fn a_thread_stands_beside_the_members_and_closes_with_its_channel() {
        let mut n = Navigator::new();
        assert!(!n.open_thread(c(50)), "no channel open");
        n.open_channel(s(1), c(1));
        assert!(n.open_thread(c(50)));
        assert!(!n.open_thread(c(50)), "already open");
        assert_eq!(n.thread_panel(), Some(c(50)));
        assert_eq!(n.visible_panes().thread, Some(c(50)));
        assert!(n.members_open());
        n.toggle_members();
        assert_eq!(n.thread_panel(), Some(c(50)), "each has its own place");

        // A pop-out floats over the thread; opening a thread closes it.
        n.toggle_popout(Popout::Pins);
        assert_eq!(n.thread_panel(), Some(c(50)));
        assert!(n.open_thread(c(50)));
        assert_eq!(n.popout_channel(Popout::Pins), None);

        assert!(n.close_thread() && !n.close_thread());
        assert_eq!(n.visible_panes().thread, None);
        n.open_thread(c(50));
        n.open_channel(s(1), c(2));
        assert_eq!(n.thread_panel(), None);
        assert!(!n.members_open(), "as the user left it");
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

    /// Edge case: a server switch keeps each server's tabs but closes the
    /// popup, and a DM that leaves the list takes its tab and popup.
    #[test]
    fn dm_tabs_stay_per_server_and_a_gone_dm_closes_its_popup() {
        let mut n = Navigator::new();
        n.open_channel(s(1), c(5));
        n.observe_dms(s(1), &[(c(40), 0), (c(41), 0)]);
        n.toggle_direct();
        assert!(n.open_dm_popup(c(40)));
        assert!(!n.direct_open(), "a pick closes the Direct panel");
        assert_eq!((n.dm_tabs(), n.open_dm()), (&[c(40)][..], Some(c(40))));
        n.open_server(s(2));
        assert!(n.dm_tabs().is_empty() && n.open_dm().is_none());
        n.open_channel(s(1), c(5));
        assert_eq!(n.dm_tabs(), [c(40)], "the first server's tabs are back");
        assert_eq!(n.open_dm(), None);
        n.open_dm_popup(c(40));
        assert!(n.observe_dms(s(1), &[(c(41), 0)]));
        assert!(n.dm_tabs().is_empty() && n.open_dm().is_none());
        n.open_dm_popup(c(41));
        assert!(n.session_ended(s(1)));
        assert_eq!(n.main(), Route::Connect);
        n.open_channel(s(1), c(5));
        assert!(n.dm_tabs().is_empty(), "an ended session's tabs are gone");
    }

    /// Edge case: a DM that took a while to open. It shows where it was
    /// asked for, and only gets a tab once the user is somewhere else.
    #[test]
    fn a_slow_dm_does_not_take_over_what_was_opened_meanwhile() {
        let start = |popup: Option<i64>| {
            let mut n = Navigator::new();
            n.open_channel(s(1), c(5));
            popup.map(|dm| n.open_dm_popup(c(dm)));
            let then = n.on_screen();
            (n, then)
        };
        let (mut n, then) = start(Some(41));
        n.minimise_dm();
        assert!(n.show_asked_dm(c(40), then));
        assert_eq!(n.open_dm(), Some(c(40)), "folding a popup is no move");

        let (mut n, then) = start(None);
        n.open_dm_popup(c(41));
        assert!(n.show_asked_dm(c(40), then));
        assert_eq!(n.open_dm(), Some(c(41)), "another DM");
        assert_eq!(n.dm_tabs(), [c(40), c(41)]);

        let (mut n, then) = start(None);
        n.open_channel(s(1), c(6));
        assert!(n.show_asked_dm(c(40), then));
        assert_eq!((n.main_channel(), n.open_dm()), (Some(c(6)), None));
        assert_eq!(n.dm_tabs(), [c(40)]);

        let (mut n, then) = start(None);
        n.open_thread(c(70));
        let in_thread = n.on_screen();
        assert!(n.show_asked_dm(c(40), then));
        assert_eq!((n.open_dm(), n.dm_tabs()), (None, &[c(40)][..]), "a thread");
        n.close_thread();
        n.show_asked_dm(c(40), in_thread);
        assert_eq!(n.open_dm(), Some(c(40)), "closing a thread is no move");
    }

    #[test]
    fn the_thread_panel_publishes_its_bottom() {
        let mut n = Navigator::new();
        n.open_channel(s(1), c(5));
        assert!(!n.visible_panes().thread_at_bottom, "no thread is open");
        n.open_thread(c(50));
        assert!(n.visible_panes().thread_at_bottom);
        assert!(n.set_thread_at_bottom(false) && !n.set_thread_at_bottom(false));
        assert!(!n.visible_panes().thread_at_bottom);
        n.open_thread(c(51));
        assert!(n.visible_panes().thread_at_bottom, "a new one opens there");
    }

    /// Edge case: the popup is read only while it is open, at the bottom
    /// and the window is focused (core reads `dm_at_bottom` with
    /// `open_dm`); minimising keeps the tab, a hidden tab swaps in.
    #[test]
    fn popup_clicks_minimise_move_to_main_and_publish_its_bottom() {
        let mut n = Navigator::new();
        n.open_channel(s(1), c(5));
        n.set_window_focused(true);
        n.open_dm_popup(c(40));
        let p = n.visible_panes();
        assert_eq!((p.open_dm, p.dm_at_bottom), (Some(c(40)), false));
        assert!(n.set_dm_at_bottom(true));
        assert!(n.visible_panes().dm_at_bottom);
        assert!(n.click_dm_tab(c(40)), "clicking the shown tab minimises");
        let p = n.visible_panes();
        assert_eq!((p.open_dm, p.dm_at_bottom), (None, false));
        assert_eq!(n.dm_tabs(), [c(40)]);
        assert!(n.click_dm_tab(c(40)));
        assert!(
            !n.visible_panes().dm_at_bottom,
            "a reopened popup is read once its view says so"
        );
        assert!(!n.click_dm_tab(c(99)), "no tab, no popup");
        n.open_dm_popup(c(41));
        n.open_dm_popup(c(42));
        assert!(n.pick_hidden_dm_tab(c(40)));
        assert_eq!(n.dm_tabs(), [c(40), c(42), c(41)]);
        assert!(n.move_dm_to_main(c(40)));
        assert_eq!((n.main_channel(), n.open_dm()), (Some(c(40)), None));
        assert_eq!(n.dm_tabs()[0], c(40), "the tab stays");
        assert!(
            !n.click_dm_tab(c(40)),
            "a DM in the main pane gets no popup"
        );
        assert!(!n.open_dm_popup(c(40)));
        assert_eq!(n.open_dm(), None);
        n.open_dm_popup(c(41));
        n.open_channel(s(1), c(41));
        assert_eq!(
            n.open_dm(),
            None,
            "opening it in the main pane leaves the popup"
        );
        n.open_channel(s(1), c(5));
        n.open_dm_popup(c(42));
        assert!(n.close_dm_tabs(&[c(42), c(41)]));
        assert_eq!((n.dm_tabs(), n.open_dm()), (&[c(40)][..], None));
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
        assert!(n.reopen_settings());
        assert_eq!(n.settings(), Some(SettingsTab::About), "the last tab");
        assert!(!n.reopen_settings(), "open already");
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

    /// The popup's size belongs to the shown server and goes with it.
    #[test]
    fn the_popup_size_is_kept_per_server_for_the_run() {
        let mut n = Navigator::new();
        assert!(!n.set_dm_popup_size(Some((500, 600))), "no server shown");
        n.open_server(s(1));
        assert!(n.set_dm_popup_size(Some((500, 600))));
        assert_eq!(n.dm_popup_size(), Some((500, 600)));
        n.open_server(s(2));
        assert_eq!(n.dm_popup_size(), None, "another server has its own");
        n.open_server(s(1));
        assert_eq!(n.dm_popup_size(), Some((500, 600)));
        n.session_ended(s(1));
        n.open_server(s(1));
        assert_eq!(n.dm_popup_size(), None, "an ended session's size is gone");
    }

    /// A call without a chat that ends while another server shows leaves
    /// nothing to come back to.
    #[test]
    fn a_server_opens_where_the_user_was_before_a_call_that_ended() {
        let mut n = Navigator::new();
        n.open_channel(s(1), c(1));
        n.open_channel(s(1), c(10));
        n.open_server(s(2));
        n.call_ended_elsewhere(s(1), c(10));
        n.open_server(s(1));
        assert_eq!(n.main_channel(), Some(c(1)));

        let mut n = Navigator::new();
        n.open_channel(s(1), c(10));
        n.open_server(s(2));
        n.call_ended_elsewhere(s(1), c(10));
        n.open_server(s(1));
        assert_eq!(n.main_channel(), None);
    }
}
