//! `MemberList`: the members of the live session for the right panel, in
//! name order, with their groups (design UI-13, [`crate::people::groups`]).

use std::collections::HashMap;
use std::sync::Arc;

use crate::people::groups::{GroupKind, MemberGroup, group};
use crate::revision::Revision;

use owncord_client::types::{
    Delta, DeltaKind, MemberRow, MemberTimeout, PresenceRow, RoleRow, SessionId, UserId, UserStatus,
};

/// One member as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// User id.
    pub user: UserId,
    /// Display name.
    pub name: Arc<str>,
    /// Lower-case name, the sort key.
    sort_key: Arc<str>,
    /// The whole profile row.
    pub row: Arc<MemberRow>,
    /// Presence; offline until a presence arrives.
    pub presence: Arc<PresenceRow>,
}

impl Member {
    /// The presence status.
    pub fn status(&self) -> UserStatus {
        self.presence.status
    }
}

/// The members of one session.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MemberList {
    session: Option<SessionId>,
    members: Vec<Member>,
    /// Where each member stands in `members`; `None` after a change of the
    /// order, until the groups are made again.
    places: Option<HashMap<UserId, usize>>,
    roles: Arc<[Arc<RoleRow>]>,
    timeouts: Arc<[MemberTimeout]>,
    groups: Arc<[MemberGroup]>,
    /// Rows changed since the groups were made.
    regroup_due: bool,
    /// Moves with everything but who is present.
    rows: Revision,
}

fn order(a: &Member, b: &Member) -> std::cmp::Ordering {
    a.sort_key
        .cmp(&b.sort_key)
        .then(a.user.get().cmp(&b.user.get()))
}

fn same(a: &Member, b: &Member) -> bool {
    Arc::ptr_eq(&a.row, &b.row) && Arc::ptr_eq(&a.presence, &b.presence)
        || (a.row == b.row && a.presence == b.presence)
}

impl Member {
    pub(crate) fn new(row: &Arc<MemberRow>, presence: Arc<PresenceRow>) -> Self {
        Self {
            user: row.id,
            name: Arc::clone(&row.name),
            sort_key: Arc::from(row.name.to_lowercase()),
            row: Arc::clone(row),
            presence,
        }
    }
}

fn offline() -> Arc<PresenceRow> {
    Arc::new(PresenceRow::new(UserStatus::Offline))
}

impl MemberList {
    /// An empty list.
    pub fn new() -> Self {
        Self::default()
    }

    /// The session the list belongs to (it follows the last member delta).
    pub fn session(&self) -> Option<SessionId> {
        self.session
    }

    /// The members, in name order.
    pub fn members(&self) -> &[Member] {
        &self.members
    }

    /// The member `user`.
    pub fn member(&self, user: UserId) -> Option<&Member> {
        self.place(user).and_then(|at| self.members.get(at))
    }

    fn place(&self, user: UserId) -> Option<usize> {
        match &self.places {
            Some(places) => places.get(&user).copied(),
            None => self.members.iter().position(|m| m.user == user),
        }
    }

    /// The groups to show, in order; entries index [`Self::members`].
    pub fn groups(&self) -> &[MemberGroup] {
        &self.groups
    }

    /// [`Self::groups`] as held: another allocation after every regroup.
    pub fn groups_shared(&self) -> &Arc<[MemberGroup]> {
        &self.groups
    }

    /// How many members are not offline.
    pub fn online(&self) -> usize {
        let present = self.groups.iter().filter(|g| g.kind != GroupKind::Offline);
        present.map(|g| g.entries.len()).sum()
    }

    /// Changes with the members' profiles, the roles and the timeouts, and
    /// not with who is present or what they do.
    pub fn rows_rev(&self) -> Revision {
        self.rows
    }

    /// The server's roles, highest position first.
    pub fn roles(&self) -> &[Arc<RoleRow>] {
        &self.roles
    }

    /// The timeouts this viewer may see; an entry past its end time is over
    /// even before the next list arrives ([`MemberTimeout::active_at`]).
    pub fn timeouts(&self) -> &[MemberTimeout] {
        &self.timeouts
    }

    fn adopt(&mut self, session: SessionId) {
        if self.session != Some(session) {
            *self = Self {
                session: Some(session),
                ..Self::default()
            };
        }
    }

    /// Applies one delta. Returns whether the list changed.
    pub fn apply(&mut self, delta: &Delta) -> bool {
        let changed = self.apply_later(delta);
        self.regroup();
        changed
    }

    /// [`Self::apply`] without the groups: call [`Self::regroup`] after the
    /// last delta of a batch, or when the list is shown.
    pub fn apply_later(&mut self, delta: &Delta) -> bool {
        let changed = self.apply_rows(delta);
        self.regroup_due |= changed;
        if changed && !matches!(delta.kind, DeltaKind::PresenceChanged { .. }) {
            self.rows.bump();
        }
        changed
    }

    /// Makes the groups again if a delta since the last time changed rows.
    pub fn regroup(&mut self) {
        if std::mem::take(&mut self.regroup_due) {
            self.groups = group(&self.members, &self.roles).into();
            let members = &self.members;
            (self.places).get_or_insert_with(|| {
                (members.iter().zip(0..))
                    .map(|(m, at)| (m.user, at))
                    .collect()
            });
        }
    }

    fn apply_rows(&mut self, delta: &Delta) -> bool {
        let session = delta.session_id;
        match &delta.kind {
            DeltaKind::MembersSnapshot { members } => {
                self.adopt(session);
                // Ids first (the last entry wins), then name order.
                let by_id: HashMap<UserId, &(Arc<MemberRow>, Arc<PresenceRow>)> =
                    members.iter().map(|e| (e.0.id, e)).collect();
                let mut next: Vec<Member> = by_id
                    .into_values()
                    .map(|(row, presence)| Member::new(row, Arc::clone(presence)))
                    .collect();
                next.sort_by(order);
                if next.len() == self.members.len()
                    && next.iter().zip(&self.members).all(|(a, b)| same(a, b))
                {
                    return false;
                }
                self.places = None;
                self.members = next;
                true
            }
            DeltaKind::MemberChanged { row } => {
                self.adopt(session);
                let presence = match self.place(row.id) {
                    Some(i) => {
                        if self.members.get(i).is_some_and(|m| *m.row == **row) {
                            return false;
                        }
                        self.members.remove(i).presence
                    }
                    None => offline(),
                };
                self.places = None;
                let m = Member::new(row, presence);
                let at = self
                    .members
                    .binary_search_by(|x| order(x, &m))
                    .unwrap_or_else(|i| i);
                self.members.insert(at, m);
                true
            }
            DeltaKind::MemberRemoved { user } if self.session == Some(session) => {
                let Some(at) = self.place(*user) else {
                    return false;
                };
                self.places = None;
                self.members.remove(at);
                true
            }
            DeltaKind::PresenceChanged { user, presence } if self.session == Some(session) => {
                let at = self.place(*user);
                match at.and_then(|at| self.members.get_mut(at)) {
                    Some(m) if *m.presence != **presence => {
                        m.presence = Arc::clone(presence);
                        true
                    }
                    _ => false,
                }
            }
            DeltaKind::RolesChanged { roles } => {
                self.adopt(session);
                self.roles = Arc::clone(roles);
                true
            }
            DeltaKind::TimeoutsChanged { timeouts } => {
                self.adopt(session);
                self.timeouts = Arc::clone(timeouts);
                true
            }
            DeltaKind::SessionEnded if self.session == Some(session) => {
                *self = Self::default();
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::Rev;

    fn d(session: u64, kind: DeltaKind) -> Delta {
        Delta {
            session_id: SessionId::new(session).unwrap(),
            rev: Rev(1),
            kind,
        }
    }
    fn member(id: i64, name: &str) -> DeltaKind {
        DeltaKind::MemberChanged {
            row: Arc::new(MemberRow::new(UserId::new(id).unwrap(), name)),
        }
    }

    #[test]
    fn members_stay_in_name_order_and_keep_presence() {
        let mut l = MemberList::new();
        assert!(l.apply(&d(1, member(2, "bob"))));
        assert!(l.apply(&d(1, member(1, "Alice"))));
        assert!(!l.apply(&d(1, member(1, "Alice"))));
        let u1 = UserId::new(1).unwrap();
        assert!(l.apply(&d(
            1,
            DeltaKind::PresenceChanged {
                user: u1,
                presence: Arc::new(PresenceRow::new(UserStatus::Online)),
            }
        )));
        // A rename moves the row and keeps its presence.
        assert!(l.apply(&d(1, member(1, "zed"))));
        let names: Vec<_> = l.members().iter().map(|m| &*m.name).collect();
        assert_eq!(names, ["bob", "zed"]);
        assert_eq!(l.members()[1].status(), UserStatus::Online);
        assert!(l.apply(&d(1, DeltaKind::MemberRemoved { user: u1 })));
        // Another session's member list replaces this one.
        assert!(l.apply(&d(2, member(9, "carol"))));
        assert_eq!(l.members().len(), 1);
        assert!(l.apply(&d(2, DeltaKind::SessionEnded)));
        assert!(l.members().is_empty());
    }

    #[test]
    fn a_snapshot_replaces_the_list_in_name_order() {
        let mut l = MemberList::new();
        assert!(l.apply(&d(1, member(5, "eve"))));
        let row = |id: i64, name: &str| Arc::new(MemberRow::new(UserId::new(id).unwrap(), name));
        let snap = DeltaKind::MembersSnapshot {
            members: Arc::from([
                (row(2, "bob"), Arc::new(PresenceRow::new(UserStatus::Idle))),
                (row(1, "Alice"), offline()),
            ]),
        };
        assert!(l.apply(&d(1, snap.clone())));
        // A duplicate id in a snapshot keeps the last entry.
        let dup = DeltaKind::MembersSnapshot {
            members: Arc::from([(row(7, "a"), offline()), (row(7, "zz"), offline())]),
        };
        assert!(l.apply(&d(1, dup)));
        assert_eq!(l.members().len(), 1);
        assert_eq!(&*l.members()[0].name, "zz");
        assert!(l.apply(&d(1, snap.clone())));
        assert!(!l.apply(&d(1, snap)));
        let names: Vec<_> = l.members().iter().map(|m| &*m.name).collect();
        assert_eq!(names, ["Alice", "bob"]);
        assert_eq!(l.members()[1].status(), UserStatus::Idle);
        // Roles and timeouts ride the same entity.
        let roles = DeltaKind::RolesChanged {
            roles: Arc::from([Arc::new(RoleRow::new(
                owncord_client::types::RoleId::new(1).unwrap(),
                "Admin",
                9,
            ))]),
        };
        assert!(l.apply(&d(1, roles)));
        assert_eq!(&*l.roles()[0].name, "Admin");
        let t = MemberTimeout::new(UserId::new(2).unwrap(), 10);
        assert!(l.apply(&d(
            1,
            DeltaKind::TimeoutsChanged {
                timeouts: Arc::from([t])
            }
        )));
        assert!(!l.timeouts()[0].active_at(10));
        // A member that arrives on its own starts offline.
        assert!(l.apply(&d(1, member(3, "cat"))));
        assert_eq!(l.members()[2].status(), UserStatus::Offline);
    }

    /// `member` finds everybody at their place after every kind of change,
    /// before and after the groups are made.
    #[test]
    fn a_member_is_found_after_every_change() {
        let mut l = MemberList::new();
        let user = |n| UserId::new(n).unwrap();
        let all_found = |l: &MemberList| {
            let found = |m: &Member| l.member(m.user).is_some_and(|f| std::ptr::eq(f, m));
            l.members().iter().all(found) && l.member(user(99)).is_none()
        };
        let online = DeltaKind::PresenceChanged {
            user: user(3),
            presence: Arc::new(PresenceRow::new(UserStatus::Online)),
        };
        let changes = [
            member(1, "a"),
            member(2, "b"),
            member(3, "c"),
            member(1, "z"),
            online,
            DeltaKind::MemberRemoved { user: user(2) },
            DeltaKind::MembersSnapshot {
                members: (4..9)
                    .map(|n| (Arc::new(MemberRow::new(user(n), "m")), offline()))
                    .collect(),
            },
            member(5, "a"),
        ];
        for change in changes {
            assert!(l.apply_later(&d(1, change.clone())), "{change:?}");
            assert!(all_found(&l), "{change:?}");
            l.regroup();
            assert!(all_found(&l), "{change:?}, grouped");
        }
        assert!(l.apply(&d(1, DeltaKind::SessionEnded)));
        assert!(l.member(user(5)).is_none());
    }

    #[test]
    fn a_batch_regroups_once_and_only_when_asked() {
        let mut l = MemberList::new();
        assert!(l.apply(&d(1, member(1, "a"))));
        let before = Arc::clone(l.groups_shared());
        for n in 2..=4 {
            assert!(l.apply_later(&d(1, member(n, "b"))));
        }
        assert!(Arc::ptr_eq(&before, l.groups_shared()));
        l.regroup();
        let made = Arc::clone(l.groups_shared());
        assert_eq!(made[0].entries.len(), 4);
        l.regroup();
        assert!(Arc::ptr_eq(&made, l.groups_shared()));
    }
}
