//! Typing indicators in the domain state.

use super::*;
use crate::delta::DeltaKind;
use owncord_proto::{ChannelId, UserId};
use tokio::time::Instant;

impl DomainState {
    /// `typing` at `now`; the signed-in user's own frames are ignored.
    pub fn apply_typing(
        &mut self,
        channel: ChannelId,
        user: UserId,
        now: Instant,
    ) -> Vec<DeltaKind> {
        if self.me.as_ref().is_some_and(|me| me.id == user) {
            return Vec::new();
        }
        self.typing.typing(channel, user, now)
    }

    /// Typing entries whose time is up at `now`.
    pub fn expire_typing(&mut self, now: Instant) -> Vec<DeltaKind> {
        self.typing.expire(now)
    }

    /// Clears every typing set (the connection dropped).
    pub fn clear_typing(&mut self) -> Vec<DeltaKind> {
        self.typing.clear()
    }

    /// When the next typing entry ends.
    pub fn next_typing_expiry(&self) -> Option<Instant> {
        self.typing.next_expiry()
    }
}
