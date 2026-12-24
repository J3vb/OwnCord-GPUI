//! The shown server's channel tree and member list, the message windows and the
//! folds of blocked runs.

use std::sync::Arc;

use gpui::{App, AppContext as _, Context, Entity};
use owncord_client::types::{ChannelId, ChannelPlace, SessionId, UserId, WindowKey};

use super::ViewModels;
use crate::channels::tree::{ChannelGroup, ChannelTree};
use crate::conversation::window::MessageWindow;
use crate::people::members::MemberList;
use crate::people::rights::Right;

impl ViewModels {
    /// The groups of the server on screen as `session`'s sidebar draws them:
    /// with the empty categories for someone who manages the channels.
    pub fn sidebar_groups(&self, session: SessionId, cx: &App) -> Vec<ChannelGroup> {
        let (tree, pins) = (self.shown_tree.read(cx), self.sidebar_pins.read(cx));
        if self.rights(session, cx).has(Right::MANAGE_CHANNELS) {
            tree.managed_sidebar(pins)
        } else {
            tree.sidebar(pins).into_owned()
        }
    }

    /// Shows a move of `session`'s channels at once
    /// ([`ChannelTree::show_moved`]).
    pub fn show_moved(
        &mut self,
        session: SessionId,
        places: &[ChannelPlace],
        cx: &mut Context<Self>,
    ) -> u64 {
        if self.held == Some(session) {
            self.shown_tree.update(cx, |t, cx| {
                cx.notify();
                t.show_moved(places)
            })
        } else {
            let rest = self.rest.get_mut(&session);
            rest.map_or(0, |r| r.tree.show_moved(places))
        }
    }

    /// Ends move `by` of `session`'s tree ([`ChannelTree::end_moved`]), on
    /// screen or not.
    pub fn end_moved(&mut self, session: SessionId, by: u64, cx: &mut Context<Self>) {
        if self.held == Some(session) {
            self.shown_tree.update(cx, |t, cx| {
                if t.end_moved(by) {
                    cx.notify();
                }
            });
        } else if let Some(rest) = self.rest.get_mut(&session) {
            rest.tree.end_moved(by);
        }
    }

    /// Whether the sidebar and the channel steps leave out `channel` of
    /// `session`: a muted one while the user hides those, unless it is
    /// `open` or holds a mention.
    pub fn left_out(&self, session: SessionId, channel: ChannelId, open: bool, cx: &App) -> bool {
        self.layout.read(cx).hide_muted()
            && !open
            && self.muted(session, channel, cx).is_some()
            && self.activity.read(cx).unread(session, channel).1 == 0
    }

    /// Whether `tree`, `members` and `windows` are `session`'s. The first
    /// session takes them, unless another one is shown. One with lists of its
    /// own in `rest` gets them back when it is shown.
    pub(super) fn holds(&mut self, session: SessionId) -> bool {
        if self.held.is_none()
            && self.shown.is_none_or(|s| s == session)
            && !self.rest.contains_key(&session)
        {
            self.held = Some(session);
        }
        self.held == Some(session)
    }

    /// The channel tree of the session on screen. Code about a given
    /// session (a call, a notification) uses [`ViewModels::tree_of`].
    pub fn shown_tree(&self) -> &Entity<ChannelTree> {
        &self.shown_tree
    }

    /// The member list of the session on screen. Code about a given
    /// session uses [`ViewModels::members_of`].
    pub fn shown_members(&self) -> &Entity<MemberList> {
        &self.shown_members
    }

    /// The channel tree of `session`, shown or not.
    pub fn tree_of<'a>(&'a self, session: SessionId, cx: &'a App) -> Option<&'a ChannelTree> {
        if self.held == Some(session) {
            Some(self.shown_tree.read(cx))
        } else {
            self.rest.get(&session).map(|r| &r.tree)
        }
    }

    /// The member list of `session`, shown or not.
    pub fn members_of<'a>(&'a self, session: SessionId, cx: &'a App) -> Option<&'a MemberList> {
        if self.held == Some(session) {
            Some(self.shown_members.read(cx))
        } else {
            self.rest.get(&session).map(|r| &r.members)
        }
    }

    /// The picture of the member `user` of `session`, as the server names
    /// it; `None` without one.
    pub fn avatar_of(&self, session: SessionId, user: UserId, cx: &App) -> Option<Arc<str>> {
        let member = self.members_of(session, cx)?.member(user)?;
        member.row.avatar.clone().filter(|a| !a.is_empty())
    }

    /// The live session of the server `key`.
    pub fn session_of(&self, key: &str, cx: &App) -> Option<SessionId> {
        let servers = self.servers.read(cx);
        let entry = servers.entries().iter().find(|e| *e.key == *key)?;
        entry.session
    }

    /// Tells the open windows whose messages fold away; adds the ones that
    /// changed to `touched`.
    pub(super) fn fold_blocked(
        &self,
        session: SessionId,
        touched: &mut Vec<WindowKey>,
        cx: &mut App,
    ) {
        let users = self.blocks.read(cx).users(session).to_vec();
        for (key, w) in &self.windows {
            if w.update(cx, |w, _| w.set_blocked(&users)) && !touched.contains(key) {
                touched.push(*key);
            }
        }
    }

    /// Every open window measures its rows again: something every row
    /// draws by changed outside the deltas (the choice for content from
    /// other sites, UI-21).
    pub fn redraw_windows(&self, cx: &mut App) {
        for w in self.windows.values() {
            w.update(cx, |w, cx| {
                w.redraw_all();
                cx.notify();
            });
        }
    }

    /// The window entity for `key` if one exists; never creates one.
    pub fn open_window(&self, key: WindowKey) -> Option<&Entity<MessageWindow>> {
        self.windows.get(&key)
    }

    /// The window entity for `key`, created empty on first use.
    pub fn window(&mut self, key: WindowKey, cx: &mut App) -> Entity<MessageWindow> {
        let tz = self.tz.clone();
        let blocked = self
            .held
            .map_or_else(Vec::new, |s| self.blocks.read(cx).users(s).to_vec());
        self.windows
            .entry(key)
            .or_insert_with(|| {
                cx.new(|_| {
                    let mut w = MessageWindow::new(key, tz);
                    w.set_blocked(&blocked);
                    w
                })
            })
            .clone()
    }

    /// The user signed in on `session`.
    pub fn me(&self, session: SessionId, cx: &App) -> Option<UserId> {
        self.servers
            .read(cx)
            .entries()
            .iter()
            .find(|e| e.session == Some(session))
            .and_then(|e| e.user)
    }

    /// The username of `user` on `session`'s server: unique there, unlike
    /// a nickname, which can be anybody's.
    pub fn username(&self, session: SessionId, user: UserId, cx: &App) -> Option<Arc<str>> {
        let member = self
            .members_of(session, cx)
            .and_then(|l| l.members().iter().find(|m| m.user == user))
            .map(|m| Arc::clone(&m.row.username));
        member.or_else(|| {
            self.direct
                .read(cx)
                .entries(session)
                .iter()
                .flat_map(|e| e.row.peers.iter())
                .find(|p| p.id == user)
                .map(|p| Arc::clone(&p.username))
        })
    }
}
