//! The accumulator as the session task and the view share it, and where deltas go.

use super::*;
use crate::delta::{DeltaGroup, WindowKey};
use owncord_proto::SessionId;
use std::collections::VecDeque;

/// What a push reported.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PushOutcome {
    /// Windows whose pending rows passed [`WINDOW_OVERFLOW_ROWS`]: the
    /// reducer pushes a `WindowSnapshot` for each.
    pub overflowed: Vec<WindowKey>,
    /// The group was dropped because its session already ended.
    pub dropped: bool,
}

/// Receives delta groups from a session's reducer. Implementations never
/// block and never wait on the UI (section 3.3).
pub trait DeltaSink: Send + Sync + 'static {
    /// Queues one group.
    fn push(&self, group: DeltaGroup) -> PushOutcome;
}

/// A [`DeltaAccumulator`] shared between session reducers (producers) and
/// the UI pump (consumer). The mutex is held only for one push or one
/// swap, never across `.await` (section 3.3). After each push `wake` runs
/// outside the lock; it must not block.
pub struct SharedAccumulator {
    inner: std::sync::Mutex<DeltaAccumulator>,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl std::fmt::Debug for SharedAccumulator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedAccumulator").finish_non_exhaustive()
    }
}

impl SharedAccumulator {
    /// An empty accumulator that calls `wake` after every push.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            inner: std::sync::Mutex::new(DeltaAccumulator::new()),
            wake: Box::new(wake),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, DeltaAccumulator> {
        // A panic while the lock was held leaves whole groups only: a push
        // or a swap either happened or did not.
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Takes every pending group (O(1) swap).
    pub fn take_all(&self) -> VecDeque<DeltaGroup> {
        self.lock().take_all()
    }

    /// Groups waiting.
    pub fn group_count(&self) -> usize {
        self.lock().group_count()
    }

    /// See [`DeltaAccumulator::close_gate`]. Linearizable with pushes: a
    /// push that returns after this call returned was dropped.
    pub fn close_gate(&self, session: SessionId) {
        self.lock().close_gate(session);
    }

    /// Groups removed by merging so far.
    pub fn merged_count(&self) -> u64 {
        self.lock().merged_count()
    }
}

impl DeltaSink for SharedAccumulator {
    fn push(&self, group: DeltaGroup) -> PushOutcome {
        let outcome = self.lock().push(group);
        (self.wake)();
        outcome
    }
}
