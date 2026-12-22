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
}
