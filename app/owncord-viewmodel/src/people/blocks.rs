//! The users the viewer has blocked, per session (D-174). Any screen that
//! shows another user's words asks here first; core sends the whole list on
//! every change.

use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::{Delta, DeltaKind, SessionId, UserId};

/// The blocked users, by session.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Blocks {
    sessions: HashMap<SessionId, Arc<[UserId]>>,
}

impl Blocks {
    /// Empty.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The users blocked in `session`, by id.
    pub fn users(&self, session: SessionId) -> &[UserId] {
        self.sessions.get(&session).map_or(&[], |u| u)
    }

    /// Whether `user` is blocked in `session`. False until the list was
    /// read.
    pub fn is_blocked(&self, session: SessionId, user: UserId) -> bool {
        self.users(session).binary_search(&user).is_ok()
    }

    /// Applies `delta`; returns whether anything changed.
    pub fn apply(&mut self, delta: &Delta) -> bool {
        let session = delta.session_id;
        match &delta.kind {
            DeltaKind::BlocksChanged { users } => {
                if self.users(session) == &users[..] {
                    return false;
                }
                self.sessions.insert(session, Arc::clone(users));
                true
            }
            DeltaKind::SessionEnded => self.sessions.remove(&session).is_some(),
            _ => false,
        }
    }
}

/// The blocked people whose things a list shows again, because its reader
/// asked for them (UI-190). It stays with the list, so another channel starts
/// without them.
#[derive(Debug, Default, Clone)]
pub struct ShownAgain {
    people: Vec<UserId>,
}

impl ShownAgain {
    /// Whose things the list leaves out, by id.
    pub fn left_out(&self, blocks: &Blocks, session: SessionId) -> Vec<UserId> {
        let blocked = blocks.users(session).iter().copied();
        blocked.filter(|u| !self.people.contains(u)).collect()
    }

    /// Shows the things of everybody who is blocked now.
    pub fn show(&mut self, blocks: &Blocks, session: SessionId) {
        self.people = blocks.users(session).to_vec();
    }

    /// Follows the block list: somebody blocked again is left out again.
    pub fn follow(&mut self, blocks: &Blocks, session: SessionId) {
        self.people.retain(|u| blocks.is_blocked(session, *u));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::Rev;

    fn s(n: u64) -> SessionId {
        SessionId::new(n).unwrap()
    }

    fn u(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    fn delta(session: SessionId, kind: DeltaKind) -> Delta {
        Delta {
            session_id: session,
            rev: Rev::default(),
            kind,
        }
    }

    fn blocked(session: SessionId, users: &[i64]) -> Delta {
        let users = users.iter().map(|n| u(*n)).collect();
        delta(session, DeltaKind::BlocksChanged { users })
    }

    #[test]
    fn the_list_is_kept_per_session_until_the_session_ends() {
        let mut b = Blocks::new();
        assert!(b.apply(&blocked(s(1), &[3, 9])));
        assert!(!b.apply(&blocked(s(1), &[3, 9])), "the same list");
        assert!(b.is_blocked(s(1), u(9)));
        assert!(!b.is_blocked(s(1), u(4)));
        assert!(!b.is_blocked(s(2), u(9)), "another server's list");

        assert!(b.apply(&blocked(s(1), &[3])));
        assert!(!b.is_blocked(s(1), u(9)));
        assert!(b.apply(&delta(s(1), DeltaKind::SessionEnded)));
        assert!(!b.is_blocked(s(1), u(3)));
    }

    /// Show is for who is blocked then: somebody blocked later is left out,
    /// and so is one who was unblocked meanwhile.
    #[test]
    fn a_list_shows_again_who_was_blocked_at_show() {
        let mut b = Blocks::new();
        let mut shown = ShownAgain::default();
        b.apply(&blocked(s(1), &[4, 9]));
        assert_eq!(shown.left_out(&b, s(1)), [u(4), u(9)]);
        shown.show(&b, s(1));
        assert_eq!(shown.left_out(&b, s(1)), []);

        b.apply(&blocked(s(1), &[6, 9]));
        shown.follow(&b, s(1));
        assert_eq!(shown.left_out(&b, s(1)), [u(6)]);
        b.apply(&blocked(s(1), &[4, 6, 9]));
        shown.follow(&b, s(1));
        assert_eq!(shown.left_out(&b, s(1)), [u(4), u(6)]);
    }
}
