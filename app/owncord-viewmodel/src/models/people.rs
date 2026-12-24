//! The people of a server: the signed-in user, what their roles allow, and how
//! the others are called.

use std::sync::Arc;

use gpui::App;
use owncord_client::types::{SessionId, UserId};

use super::ViewModels;
use crate::people::members::Member;
use crate::people::rights::Rights;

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

    /// What the signed-in user's roles allow on `session`'s server; nothing
    /// until its members and roles came.
    pub fn rights(&self, session: SessionId, cx: &App) -> Rights {
        let me = self.me(session, cx);
        let list = self.members_of(session, cx);
        let (Some(me), Some(list)) = (me, list) else {
            return Rights::default();
        };
        list.member(me).map_or(Rights::default(), |m| {
            Rights::of(list.roles(), &m.row.role_ids)
        })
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
