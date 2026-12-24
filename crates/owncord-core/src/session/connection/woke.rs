//! What a session does when the computer wakes up: a connection from before a
//! long sleep is given up at once, and dials that fail while the network is
//! still coming back are tried again soon.

use std::time::Duration;

use tokio::time::Instant;

use crate::session::{AttemptCtx, AttemptEnd, Live, Phase, Task};

/// After this long asleep the server has closed the connection: it drops a
/// client that misses a ping, at the latest 50 s after its last answer.
const LONG_SLEEP: Duration = Duration::from_secs(60);

/// The network may take this long to come back after a wake. A dial that
/// fails meanwhile is not counted, so the waits do not grow.
const NETWORK_BACK: Duration = Duration::from_secs(20);

impl Task {
    /// The computer woke up after `asleep`: failures are counted from zero.
    /// Returns whether the last dial, and the connection it made, are from
    /// before a sleep the server does not wait out.
    pub(super) fn woke(&mut self, asleep: Duration) -> bool {
        self.backoff.reset();
        self.woke_at = Some(Instant::now());
        self.wake_next_dial = true;
        // By the clock on the wall: the news may come a little after the
        // wake, when a new dial already runs.
        let asleep_ms = u64::try_from(asleep.as_millis()).unwrap_or(u64::MAX);
        let fell_asleep = self.clock.now_ms().saturating_sub(asleep_ms);
        asleep >= LONG_SLEEP && self.dialled_ms <= fell_asleep
    }

    /// [`Task::woke`] while waiting `until` the next dial. Returns whether
    /// to dial now. A wait that must not be cut short is over when the
    /// sleep was longer: its timer may have stood still meanwhile.
    pub(super) fn woke_waiting(
        &mut self,
        asleep: Duration,
        until: Instant,
        shortenable: bool,
    ) -> bool {
        let before = self.woke(asleep);
        let slept_past = || {
            let end = Instant::now().checked_add(asleep);
            end.is_none_or(|end| until <= end)
        };
        shortenable || (before && slept_past())
    }

    /// [`Task::woke`] with an open socket. After a short sleep, or on a
    /// connection made since, it is asked whether it still lives.
    pub(super) fn woke_open(
        &mut self,
        asleep: Duration,
        live: &Live,
        ctx: &mut AttemptCtx,
    ) -> Option<AttemptEnd> {
        if self.woke(asleep) {
            // Announced before the sleep: it is over, or drops the next
            // connection like any other. Calls join again as after a drop.
            self.restart_recovery |= self.restart.take().is_some();
            return Some(AttemptEnd::Woke);
        }
        if matches!(ctx.phase, Phase::Connected(_)) {
            self.wake(live, ctx);
        }
        None
    }

    /// Counts a dial that failed and returns the wait before the next one.
    pub(super) fn dial_failed(&mut self) -> Duration {
        if self.woke_at.is_some_and(|at| at.elapsed() < NETWORK_BACK) {
            self.backoff.reset();
        }
        self.backoff.fail(&mut self.rng)
    }
}
