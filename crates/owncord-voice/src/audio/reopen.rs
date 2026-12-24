//! When a stream of its own (a clip, a recording) that stopped is opened
//! again. The call has rules of its own (`system.rs`).

use std::time::{Duration, Instant};

const fn or_in_tests(real: Duration, test: Duration) -> Duration {
    if cfg!(test) { test } else { real }
}

/// How often the thread of such a stream looks after it.
pub(crate) const HEALTH_EVERY: Duration =
    or_in_tests(Duration::from_millis(100), Duration::from_millis(5));

/// A stream that stops sooner than this after it opened is not tried again.
pub(crate) const SETTLED: Duration =
    or_in_tests(Duration::from_secs(1), Duration::from_millis(300));

/// How long a stream that ran is tried again: the system may take a moment
/// to name another device, and a sound server to restart.
const REOPEN_FOR: Duration = or_in_tests(Duration::from_secs(2), Duration::from_millis(500));

/// Whether a stream is worth another try.
pub(crate) struct Reopen {
    opened: Instant,
    until: Instant,
}

impl Reopen {
    /// None yet: the first stream has one try.
    pub(crate) fn new() -> Self {
        let now = Instant::now();
        Self {
            opened: now,
            until: now,
        }
    }

    pub(crate) fn opened(&mut self) {
        self.opened = Instant::now();
    }

    /// The stream that was open stopped. Whether to open another one.
    pub(crate) fn after_a_stop(&mut self) -> bool {
        if self.opened.elapsed() >= SETTLED {
            self.until = Instant::now() + REOPEN_FOR;
        }
        self.go_on()
    }

    /// It did not open. Whether to try again after [`HEALTH_EVERY`].
    pub(crate) fn go_on(&self) -> bool {
        Instant::now() < self.until
    }
}
