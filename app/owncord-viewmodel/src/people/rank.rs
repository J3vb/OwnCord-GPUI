//! Who stands above whom: the server refuses to act on a member whose
//! highest role is not below the user's own, so nothing is offered there.

use std::sync::Arc;

use gpui::App;
use owncord_client::types::{RoleId, RoleRow, SessionId, UserId};

use crate::{Right, Rights, ViewModels};

/// The highest position among `held`; `None` for no role the server sent.
fn top(roles: &[Arc<RoleRow>], held: &[RoleId]) -> Option<i64> {
    let held = roles.iter().filter(|r| held.contains(&r.id));
    held.map(|r| r.position).max()
}

/// The owner's role and the position it stands at.
const OWNER: (i64, i64) = (1, 100);

/// Whether `held` make their holder the server's owner.
fn owns(roles: &[Arc<RoleRow>], held: &[RoleId]) -> bool {
    let mut held = roles.iter().filter(|r| held.contains(&r.id));
    held.any(|r| r.id.get() == OWNER.0 || r.position >= OWNER.1)
}

impl ViewModels {
    /// Whether the signed-in user stands above somebody with the roles
    /// `held` on `session`'s server; `false` until its members came.
    pub fn outranks(&self, session: SessionId, held: &[RoleId], cx: &App) -> bool {
        let me = self.servers.read(cx).user(session);
        let list = self.members_of(session, cx);
        let (Some(me), Some(list)) = (me, list) else {
            return false;
        };
        let row = list.members().iter().find(|m| m.user == me);
        let mine = row.and_then(|m| top(list.roles(), &m.row.role_ids));
        mine > top(list.roles(), held)
    }

    /// The roles of `session`'s server that the signed-in user may give a
    /// member with the roles `held`, or take from them; the highest first.
    pub fn changeable_roles(
        &self,
        session: SessionId,
        held: &[RoleId],
        cx: &App,
    ) -> Vec<Arc<RoleRow>> {
        let mine = self.rights(session, cx);
        if !mine.has(Right::MANAGE_ROLES) || !self.outranks(session, held, cx) {
            return Vec::new();
        }
        let me = self.servers.read(cx).user(session);
        let list = self.members_of(session, cx);
        let (Some(me), Some(list)) = (me, list) else {
            return Vec::new();
        };
        let all = list.roles();
        let owner = (list.member(me)).is_some_and(|m| owns(all, &m.row.role_ids));
        let theirs = Rights::of(all, held);
        let may = |role: &RoleRow| {
            self.outranks(session, &[role.id], cx)
                && if held.contains(&role.id) {
                    mine.may_take(role, owner)
                } else {
                    mine.may_give(role, theirs, owner)
                }
        };
        let mut roles: Vec<_> = all.iter().filter(|r| may(r)).cloned().collect();
        roles.sort_by_key(|r| std::cmp::Reverse(r.position));
        roles
    }

    /// Whether the member `user` of `session`'s server stands as high as the
    /// signed-in user, or higher. Nobody knows it of somebody who is not in
    /// its list (banned, or gone): that is `false`.
    pub fn stands_as_high(&self, session: SessionId, user: UserId, cx: &App) -> bool {
        let list = self.members_of(session, cx);
        let row = list.and_then(|l| l.members().iter().find(|m| m.user == user));
        row.is_some_and(|m| !self.outranks(session, &m.row.role_ids, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_highest_role_counts_and_an_unknown_one_does_not() {
        let id = |n| RoleId::new(n).unwrap();
        let roles = [
            Arc::new(RoleRow::new(id(1), "Owner", 100)),
            Arc::new(RoleRow::new(id(2), "Member", 1)),
        ];
        assert_eq!(top(&roles, &[id(2), id(1)]), Some(100));
        assert_eq!(top(&roles, &[id(9)]), None);
        assert!(top(&roles, &[id(2)]) > top(&roles, &[]));
        assert!(top(&roles, &[id(1)]) <= top(&roles, &[id(1)]), "an equal");
    }
}
