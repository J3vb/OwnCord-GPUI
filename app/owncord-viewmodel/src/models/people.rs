//! The people of a server: the signed-in user, what their roles allow, and how
//! the others are called.

use std::sync::Arc;

use gpui::App;
use owncord_client::types::{ChannelId, Delta, SessionId, UserId};

use super::ViewModels;
use crate::people::members::Member;
use crate::people::rights::Rights;

/// What a change of a server's members means for the screens.
pub(super) struct MembersShown {
    /// The member list on screen follows it.
    pub(super) list: bool,
    /// So do the people in the call.
    pub(super) voice: bool,
}

impl ViewModels {
    /// The user signed in on `session`.
    pub fn me(&self, session: SessionId, cx: &App) -> Option<UserId> {
        self.servers.read(cx).user(session)
    }

    /// The viewer's row in the member list on screen: the truth about their
    /// status (D-265).
    pub fn own_member<'a>(&self, cx: &'a App) -> Option<&'a Member> {
        let members = self.shown_members.read(cx);
        members.member(self.me(members.session()?, cx)?)
    }

    /// Hands a change of the members of `session` to the list that shows
    /// them, or keeps it for when the server is shown.
    pub(super) fn members_changed(
        &mut self,
        session: SessionId,
        delta: &Delta,
        cx: &mut App,
    ) -> MembersShown {
        if self.holds(session) {
            let list = self.shown_members.update(cx, |m, _| m.apply_later(delta));
            return MembersShown { list, voice: list };
        }
        // Regrouped when the server is shown.
        let rest = self.rest.entry(session).or_default();
        let changed = rest.members.apply_later(delta);
        // The call view names these people.
        let voice = changed && (self.voice.read(cx).place()).is_some_and(|p| p.0 == session);
        MembersShown { list: false, voice }
    }

    /// Names the user of `session` as their row in the member list does: what
    /// the sign-in said is only right until they change it, here or on
    /// another device.
    pub(super) fn follow_own_name(&self, session: SessionId, cx: &mut App) {
        let me = self.servers.read(cx).user(session);
        let row = me.and_then(|me| self.members_of(session, cx)?.member(me));
        let Some(name) = row.map(|m| Arc::clone(&m.name)) else {
            return;
        };
        self.servers.update(cx, |s, cx| {
            if s.set_user_name(session, &name) {
                cx.notify();
            }
        });
    }

    /// The server of `session` is ready once its people are there: they come
    /// with its first `ready`, and nothing before that has them.
    pub(super) fn follow_ready(&self, session: SessionId, cx: &mut App) {
        let people = self.members_of(session, cx);
        if people.is_none_or(|l| l.members().is_empty()) {
            return;
        }
        self.servers.update(cx, |s, cx| {
            if s.set_ready(session) {
                cx.notify();
            }
        });
    }

    /// The session of the server `key` the user is signed in on; `None` when
    /// it ended for good and only its tab is left.
    pub fn signed_in_to(&self, key: &str, cx: &App) -> Option<SessionId> {
        let session = self.session_of(key, cx)?;
        let ended = self.servers.read(cx).entry(session)?.ended.is_some();
        (!ended).then_some(session)
    }

    /// Conversations of `session` were listed again: their drafts count.
    pub(super) fn take_drafts_in(
        &self,
        session: SessionId,
        listed: impl Iterator<Item = ChannelId> + Clone,
        cx: &mut App,
    ) {
        self.drafts.update(cx, |d, _| {
            d.channels_listed(session, |c| listed.clone().any(|id| id == c));
        });
    }

    /// What the signed-in user's roles allow on `session`'s server; nothing
    /// until its members and roles came.
    pub fn rights(&self, session: SessionId, cx: &App) -> Rights {
        self.known_rights(session, cx).unwrap_or_default()
    }

    /// [`Self::rights`], or `None` while they are not known: the user's own
    /// member row is still to come, or none of its roles is. On the server
    /// every member holds a role.
    pub fn known_rights(&self, session: SessionId, cx: &App) -> Option<Rights> {
        let me = self.servers.read(cx).user(session)?;
        let list = self.members_of(session, cx)?;
        let held = &list.member(me)?.row.role_ids;
        let known = list.roles().iter().any(|r| held.contains(&r.id));
        known.then(|| Rights::of(list.roles(), held))
    }

    /// The username of `user` on `session`'s server: unique there, unlike
    /// a nickname, which can be anybody's.
    pub fn username(&self, session: SessionId, user: UserId, cx: &App) -> Option<Arc<str>> {
        let member = self
            .members_of(session, cx)
            .and_then(|l| l.member(user))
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

    /// The picture of the member `user` of `session`, as the server names
    /// it; `None` without one.
    pub fn avatar_of(&self, session: SessionId, user: UserId, cx: &App) -> Option<Arc<str>> {
        let member = self.members_of(session, cx)?.member(user)?;
        member.row.avatar.clone().filter(|a| !a.is_empty())
    }
}
