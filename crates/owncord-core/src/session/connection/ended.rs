//! How a connection ended, and why: one line in the log for each one lost.

use std::sync::PoisonError;
use std::time::Duration;

use tokio::time::Instant;

use crate::error::TerminalReason;
use crate::session::{AttemptCtx, Live, Phase, Task, bump};

/// Why a connection to the server was lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DropCause {
    /// The server closed it, or the network cut it (then without a code).
    Closed {
        /// The close code the server sent.
        code: Option<u16>,
    },
    /// Reading from it failed.
    ReadFailed,
    /// A frame could not be written.
    WriteFailed,
    /// Frames waited unwritten until a heartbeat had no room.
    WriterFull,
    /// Frames came faster than the session took them.
    ReaderFull,
    /// The server said nothing for too long.
    Silent,
    /// The server did not answer the sign-in in time.
    NoAnswer,
    /// A frame was missing: a new connection asks for the full state.
    Gap,
    /// A frame could not be read, with the same result.
    Unreadable,
}

/// How a connection attempt ended.
pub(in crate::session) enum AttemptEnd {
    /// The connection is lost; `healthy` says how long it was
    /// authenticated.
    Dropped {
        why: DropCause,
        healthy: Option<Duration>,
    },
    /// `SERVER_BUSY` before `auth_ok`.
    Busy(Duration),
    /// A `cseq` gap, an unreadable frame or a certificate the user no longer
    /// trusts: redial now with `last_seq`.
    GapResume,
    /// The connection is from before a long sleep: redial now.
    Woke,
    /// `auth_ok` or `ready` did not decode, or a frame panicked: the
    /// connection is of no use. `healthy` as above.
    Unreadable { healthy: Option<Duration> },
    /// A terminal outcome.
    Terminal(TerminalReason),
    /// Teardown began: the writer is kept for the final frames.
    Stopped,
}

impl AttemptEnd {
    /// The connection of `ctx` is lost.
    pub(in crate::session) fn dropped(why: DropCause, ctx: &AttemptCtx) -> Self {
        let healthy = healthy(ctx);
        Self::Dropped { why, healthy }
    }

    /// The connection of `ctx` is of no use any more.
    pub(in crate::session) fn unreadable(ctx: &AttemptCtx) -> Self {
        let healthy = healthy(ctx);
        Self::Unreadable { healthy }
    }

    /// Why the connection was lost, unless one of the sides ended it on
    /// purpose. What the socket said itself counts first: a write to a
    /// closed one fails as well.
    fn cause(&self, ctx: &AttemptCtx) -> Option<DropCause> {
        match self {
            Self::Dropped { why, .. } => Some(ctx.lost.unwrap_or(*why)),
            Self::GapResume => ctx.gap.map(|(_, why)| why),
            Self::Unreadable { .. } => Some(DropCause::Unreadable),
            Self::Busy(_) | Self::Woke | Self::Terminal(_) | Self::Stopped => None,
        }
    }
}

/// How long the attempt has been signed in.
fn healthy(ctx: &AttemptCtx) -> Option<Duration> {
    match ctx.phase {
        Phase::Connected(since) => Some(Instant::now().saturating_duration_since(since)),
        Phase::AwaitingAuth => None,
    }
}

impl Task {
    /// The attempt has ended: nothing is sent or called on it any more.
    pub(in crate::session) fn attempt_over(
        &mut self,
        end: AttemptEnd,
        live: Live,
        ctx: &AttemptCtx,
    ) -> (AttemptEnd, Live) {
        self.presence.connection_lost(Instant::now());
        self.calls_disconnected();
        if let Some(cause) = end.cause(ctx) {
            let connected_s = healthy(ctx).map(|d| d.as_secs());
            let session = self.id.get();
            tracing::info!(session, ?cause, connected_s, "the connection was lost");
            bump(&self.counters.drops);
            let mut last = (self.counters.last_drop.lock()).unwrap_or_else(PoisonError::into_inner);
            *last = Some(cause);
        }
        (end, live)
    }
}
