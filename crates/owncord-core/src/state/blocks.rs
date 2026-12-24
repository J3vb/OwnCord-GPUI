//! Blocked users in the domain state.

use super::*;
use crate::blocks::BlockRead;
use crate::delta::DeltaKind;
use owncord_proto::UserId;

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
