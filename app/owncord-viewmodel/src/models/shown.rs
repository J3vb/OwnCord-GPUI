//! Each server's channel tree and member list: the entities have those of the
//! one on screen, the others keep theirs aside.

use gpui::{App, Context, Entity};
use owncord_client::types::{ChannelId, ChannelPlace, SessionId};

use super::ViewModels;
use crate::channels::tree::{ChannelGroup, ChannelTree};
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
}
