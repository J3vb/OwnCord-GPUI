//! The users the signed-in user has blocked (D-174). The server owns the
//! list and sends no event when it changes, so the session reads it at
//! every connection and applies its own blocks and unblocks when the server
//! has answered them. Pure state: the calls live in `session::blocks`.

use super::*;
use crate::delta::DeltaKind;
use owncord_proto::UserId;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A started block list read ([`BlockState::begin_read`]): hand it back with
/// the result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockRead {
    seq: u64,
    rev: u64,
}

/// The calls out for one user.
#[derive(Debug, Default, Clone, Copy)]
struct Writes {
    in_flight: u32,
    /// Two calls were out at once: which one the server took last is not
    /// known from the answers.
    overlapped: bool,
}

/// The blocked users of one session.
#[derive(Debug, Default)]
pub struct BlockState {
    users: BTreeSet<UserId>,
    /// Bumped by every answered block or unblock.
    rev: u64,
    /// The `rev` at which an answer last touched each user.
    touched: BTreeMap<UserId, u64>,
    /// Bumped by every read begun.
    read_seq: u64,
    /// The newest read that landed: an older one is dropped.
    landed: u64,
    writes: BTreeMap<UserId, Writes>,
}

impl BlockState {
    /// Empty: nobody is blocked until the first read lands.
    pub fn new() -> Self {
        Self::default()
    }

    /// The blocked users, by id.
    pub fn list(&self) -> Arc<[UserId]> {
        self.users.iter().copied().collect()
    }

    /// Whether `user` is blocked.
    pub fn contains(&self, user: UserId) -> bool {
        self.users.contains(&user)
    }

    /// Starts a read of the list: answers from now on outrank what it
    /// brings.
    pub fn begin_read(&mut self) -> BlockRead {
        self.read_seq += 1;
        BlockRead {
            seq: self.read_seq,
            rev: self.rev,
        }
    }

    /// A read landed. One begun before a read that already landed is
    /// dropped; otherwise it replaces the list, except for a user a block or
    /// unblock touched since the read began. Answers whether the list
    /// changed.
    pub fn apply_list(&mut self, read: BlockRead, list: &[UserId]) -> bool {
        if read.seq <= self.landed {
            return false;
        }
        self.landed = read.seq;
        // What this read has seen needs no mark: a read that lands later
        // began later.
        self.touched.retain(|_, at| *at > read.rev);
        let mut next: BTreeSet<UserId> = list
            .iter()
            .filter(|u| !self.touched.contains_key(u))
            .copied()
            .collect();
        next.extend(self.touched.keys().filter(|u| self.users.contains(u)));
        let changed = next != self.users;
        self.users = next;
        changed
    }

    /// The server blocked (or unblocked) `user`. Answers whether the list
    /// changed.
    pub fn apply(&mut self, user: UserId, blocked: bool) -> bool {
        self.rev += 1;
        self.touched.insert(user, self.rev);
        if blocked {
            self.users.insert(user)
        } else {
            self.users.remove(&user)
        }
    }

    /// A block or unblock of `user` goes out.
    pub fn begin_write(&mut self, user: UserId) {
        let w = self.writes.entry(user).or_default();
        w.overlapped |= w.in_flight > 0;
        w.in_flight += 1;
    }

    /// A block or unblock of `user` was answered. True when it was the last
    /// of several that were out at once: the list must be read again.
    pub fn end_write(&mut self, user: UserId) -> bool {
        let Some(w) = self.writes.get_mut(&user) else {
            return false;
        };
        w.in_flight = w.in_flight.saturating_sub(1);
        if w.in_flight > 0 {
            return false;
        }
        let overlapped = w.overlapped;
        self.writes.remove(&user);
        overlapped
    }
}

impl DomainState {
    // ----- blocked users ---------------------------------------------------

    /// Whether the signed-in user has blocked `user`.
    pub fn is_blocked(&self, user: UserId) -> bool {
        self.blocks.contains(user)
    }

    /// Starts a `GET /blocks` read.
    pub fn begin_block_read(&mut self) -> BlockRead {
        self.blocks.begin_read()
    }

    /// The read landed: see [`BlockState::apply_list`].
    pub fn apply_block_list(&mut self, read: BlockRead, list: &[UserId]) -> Vec<DeltaKind> {
        let changed = self.blocks.apply_list(read, list);
        self.blocks_delta(changed)
    }

    /// A block or unblock of `user` goes out.
    pub fn begin_block_write(&mut self, user: UserId) {
        self.blocks.begin_write(user);
    }

    /// It was answered: see [`BlockState::end_write`].
    pub fn end_block_write(&mut self, user: UserId) -> bool {
        self.blocks.end_write(user)
    }

    /// The server took a block or unblock of `user`.
    pub fn apply_block(&mut self, user: UserId, blocked: bool) -> Vec<DeltaKind> {
        let changed = self.blocks.apply(user, blocked);
        self.blocks_delta(changed)
    }

    fn blocks_delta(&self, changed: bool) -> Vec<DeltaKind> {
        if changed {
            vec![DeltaKind::BlocksChanged {
                users: self.blocks.list(),
            }]
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    fn ids(s: &BlockState) -> Vec<i64> {
        s.list().iter().map(|u| u.get()).collect()
    }

    #[test]
    fn a_read_replaces_the_list_and_says_whether_it_changed() {
        let mut s = BlockState::new();
        let r = s.begin_read();
        assert!(s.apply_list(r, &[u(9), u(3)]));
        assert_eq!(ids(&s), [3, 9]);
        let r = s.begin_read();
        assert!(!s.apply_list(r, &[u(3), u(9)]), "the same set is no change");
        let r = s.begin_read();
        assert!(s.apply_list(r, &[]));
        assert!(!s.contains(u(3)));
    }

    #[test]
    fn a_read_begun_before_a_block_or_unblock_does_not_undo_it() {
        let mut s = BlockState::new();
        let r = s.begin_read();
        s.apply_list(r, &[u(3)]);
        let old = s.begin_read();
        assert!(s.apply(u(3), false));
        assert!(s.apply(u(5), true));
        // The old snapshot still holds 3, not 5, and brings 7.
        assert!(s.apply_list(old, &[u(3), u(7)]));
        assert_eq!(ids(&s), [5, 7]);
        // A read begun after both is the word again.
        let new = s.begin_read();
        assert!(s.apply_list(new, &[u(3)]));
        assert_eq!(ids(&s), [3]);
    }

    #[test]
    fn an_older_read_does_not_replace_a_newer_one_but_a_failed_newer_one_costs_nothing() {
        let mut s = BlockState::new();
        let (first, second) = (s.begin_read(), s.begin_read());
        s.apply_list(second, &[u(2)]);
        assert!(!s.apply_list(first, &[u(1)]));
        assert_eq!(ids(&s), [2]);
        let third = s.begin_read();
        let _failed = s.begin_read();
        assert!(s.apply_list(third, &[u(4)]));
        assert_eq!(ids(&s), [4]);
    }

    #[test]
    fn overlapping_calls_for_one_user_ask_for_a_read_after_the_last() {
        let mut s = BlockState::new();
        s.begin_write(u(1));
        assert!(!s.end_write(u(1)), "one call alone is its own word");
        s.begin_write(u(1));
        s.begin_write(u(2));
        s.begin_write(u(1));
        assert!(!s.end_write(u(1)));
        assert!(!s.end_write(u(2)), "another user does not count");
        assert!(s.end_write(u(1)));
        s.begin_write(u(1));
        assert!(!s.end_write(u(1)), "the overlap is over");
    }
}
