//! `MemberList`: the members of the live session for the right panel, in
//! name order. Roles and their groups arrive with the member lane (phase 1
//! lane F); step 1 shows one list.

use std::sync::Arc;

use owncord_client::types::{Delta, DeltaKind, SessionId, UserId};

/// One member as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// User id.
    pub user: UserId,
    /// Display name.
    pub name: Arc<str>,
    /// Presence status (`online`, `idle`, ...), when known.
    pub status: Option<Arc<str>>,
}

/// The members of one session.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MemberList {
    session: Option<SessionId>,
    members: Vec<Member>,
}

fn order(a: &Member, b: &Member) -> std::cmp::Ordering {
    a.name
        .to_lowercase()
        .cmp(&b.name.to_lowercase())
        .then(a.user.get().cmp(&b.user.get()))
}

impl MemberList {
    /// An empty list.
    pub fn new() -> Self {
        Self::default()
    }

    /// The members, in name order.
    pub fn members(&self) -> &[Member] {
        &self.members
    }

    fn adopt(&mut self, session: SessionId) {
        if self.session != Some(session) {
            self.session = Some(session);
            self.members.clear();
        }
    }

    /// Applies one delta. Returns whether the list changed.
    pub fn apply(&mut self, delta: &Delta) -> bool {
        let session = delta.session_id;
        match &delta.kind {
            DeltaKind::MemberChanged { row } => {
                self.adopt(session);
                let status = match self.members.iter().position(|m| m.user == row.id) {
                    Some(i) => {
                        if self.members.get(i).is_some_and(|m| m.name == row.name) {
                            return false;
                        }
                        self.members.remove(i).status
                    }
                    None => None,
                };
                let m = Member {
                    user: row.id,
                    name: Arc::clone(&row.name),
                    status,
                };
                let at = self
                    .members
                    .binary_search_by(|x| order(x, &m))
                    .unwrap_or_else(|i| i);
                self.members.insert(at, m);
                true
            }
            DeltaKind::MemberRemoved { user } if self.session == Some(session) => {
                let before = self.members.len();
                self.members.retain(|m| m.user != *user);
                before != self.members.len()
            }
            DeltaKind::PresenceChanged { user, status } if self.session == Some(session) => {
                match self.members.iter_mut().find(|m| m.user == *user) {
                    Some(m) if m.status.as_ref() != Some(status) => {
                        m.status = Some(Arc::clone(status));
                        true
                    }
                    _ => false,
                }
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
    use owncord_client::types::{MemberRow, Rev};

    fn d(session: u64, kind: DeltaKind) -> Delta {
        Delta {
            session_id: SessionId::new(session).unwrap(),
            rev: Rev(1),
            kind,
        }
    }
    fn member(id: i64, name: &str) -> DeltaKind {
        DeltaKind::MemberChanged {
            row: Arc::new(MemberRow {
                id: UserId::new(id).unwrap(),
                name: Arc::from(name),
            }),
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
                status: Arc::from("online"),
            }
        )));
        // A rename moves the row and keeps its presence.
        assert!(l.apply(&d(1, member(1, "zed"))));
        let names: Vec<_> = l.members().iter().map(|m| &*m.name).collect();
        assert_eq!(names, ["bob", "zed"]);
        assert_eq!(l.members()[1].status.as_deref(), Some("online"));
        assert!(l.apply(&d(1, DeltaKind::MemberRemoved { user: u1 })));
        // Another session's member list replaces this one.
        assert!(l.apply(&d(2, member(9, "carol"))));
        assert_eq!(l.members().len(), 1);
        assert!(l.apply(&d(2, DeltaKind::SessionEnded)));
        assert!(l.members().is_empty());
    }
}
