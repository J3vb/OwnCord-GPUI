//! A wall clock the test moves by hand.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use owncord_core::WallClock;

/// A wall clock that follows tokio time plus a manual offset, so a test can
/// simulate a suspend: wall time jumps while monotonic time does not.
#[derive(Debug, Clone)]
pub struct ManualClock {
    base_ms: u64,
    start: tokio::time::Instant,
    jump_ms: Arc<AtomicU64>,
}

impl ManualClock {
    /// A clock starting at `base_ms` Unix ms.
    pub fn new(base_ms: u64) -> Self {
        Self {
            base_ms,
            start: tokio::time::Instant::now(),
            jump_ms: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Moves wall time forward by `ms` without moving tokio time.
    pub fn jump(&self, ms: u64) {
        self.jump_ms.fetch_add(ms, Ordering::SeqCst);
    }
}

impl WallClock for ManualClock {
    fn now_ms(&self) -> u64 {
        let elapsed = u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.base_ms
            .saturating_add(elapsed)
            .saturating_add(self.jump_ms.load(Ordering::SeqCst))
    }
}
