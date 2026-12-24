//! What the session does with a message it could not read, or that made it
//! panic halfway.

use crate::delta::{DeltaKind, Rev};
use crate::session::connection::healthy;
use crate::session::{AttemptCtx, AttemptEnd, Phase, Task, bump};
use owncord_proto::{DecodeError, ServerMsgType};

impl Task {
    /// Reading a frame panicked (section 6.4). It may have changed half of
    /// what it changes, so nothing of this connection is trusted: a new one
    /// starts from the full state and tells the screen everything.
    pub(in crate::session) fn frame_panicked(&mut self, ctx: &AttemptCtx) -> AttemptEnd {
        tracing::error!("reading a frame panicked; signing in again for the full state");
        bump(&self.counters.decode_failures);
        self.first_auth = None;
        self.full_state_owed = true;
        self.screen_behind = true;
        AttemptEnd::Unreadable {
            healthy: healthy(ctx),
        }
    }

    /// What the screen may have missed ([`Self::frame_panicked`]).
    pub(in crate::session) fn catch_screen_up(&mut self, rev: Rev) -> Vec<DeltaKind> {
        if !std::mem::take(&mut self.screen_behind) {
            return Vec::new();
        }
        let mut out = self.told.leftovers(&self.domain);
        out.extend(self.domain.everything(rev));
        out.extend(self.all_calls());
        out
    }

    /// A message that is not even an envelope. It may have been one in the
    /// sequence, so the session asks for the full state.
    pub(in crate::session) fn on_formless(&mut self, ctx: &mut AttemptCtx) {
        if !matches!(ctx.phase, Phase::Connected(_)) {
            return;
        }
        if ctx.gap_at.is_none() {
            tracing::warn!("a server message without a known form");
        }
        bump(&self.counters.decode_failures);
        self.full_state_owed = true;
        self.arm_gap(ctx);
    }

    /// A known message that could not be read: counted, and logged once per
    /// kind and connection. The caller uses up its place in the sequence;
    /// what it said comes back with the full state.
    pub(in crate::session) fn on_unread(
        &mut self,
        kind: ServerMsgType,
        in_sequence: bool,
        e: &DecodeError,
        ctx: &mut AttemptCtx,
    ) -> Option<AttemptEnd> {
        if ctx.unread_kinds.insert(kind) {
            tracing::warn!(error = %e, "a server message could not be read");
        }
        bump(&self.counters.decode_failures);
        if kind == ServerMsgType::Ready {
            // Sent once and without a `seq`: nothing would bring it again on
            // this socket.
            self.full_state_owed = true;
            return Some(AttemptEnd::Unreadable {
                healthy: healthy(ctx),
            });
        }
        if in_sequence {
            self.full_state_owed = true;
            self.arm_gap(ctx);
        }
        None
    }
}
