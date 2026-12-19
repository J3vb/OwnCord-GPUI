//! When the user counts as away, for auto-idle (the current client's
//! `lib/presence/autoIdle.ts`). Pure: the app feeds it input in its own
//! windows, activity the OS cannot see (speaking in a call, sending) and a
//! poll of the system idle time, and reports the answer to every session,
//! which owns the status rules (`owncord-core::presence`).
//!
//! While the OS can say how long the system has been idle, it decides when
//! the user goes away; input in our windows still brings them back at once.
//! Where it cannot, ten minutes without input in our windows counts.

use std::time::{Duration, Instant};

/// How long without input before the user counts as away.
pub const AUTO_IDLE_AFTER: Duration = Duration::from_secs(10 * 60);

/// How often the app reads the system idle time.
pub const IDLE_POLL: Duration = Duration::from_secs(30);

/// The least time between two input bookkeeping runs (input events fire
/// many times a second; the delay is minutes).
pub const INPUT_THROTTLE: Duration = Duration::from_secs(1);

/// The away state.
#[derive(Debug, Clone)]
pub struct AwayWatch {
    delay: Duration,
    last_input: Instant,
    last_activity: Option<Instant>,
    away: bool,
}

impl AwayWatch {
    /// A watch that starts present at `now`.
    pub fn new(now: Instant) -> Self {
        Self::with_delay(now, AUTO_IDLE_AFTER)
    }

    /// The same with another delay (tests).
    pub fn with_delay(now: Instant, delay: Duration) -> Self {
        Self {
            delay,
            last_input: now,
            last_activity: None,
            away: false,
        }
    }

    /// Whether the user counts as away now.
    pub fn is_away(&self) -> bool {
        self.away
    }

    /// Input in one of our windows. Returns `Some(false)` when it ends an
    /// away (report it at once); otherwise `None`. Throttled: bookkeeping
    /// runs at most once per [`INPUT_THROTTLE`] while present.
    pub fn input(&mut self, now: Instant) -> Option<bool> {
        if self.away {
            self.away = false;
            self.last_input = now;
            return Some(false);
        }
        if now.saturating_duration_since(self.last_input) >= INPUT_THROTTLE {
            self.last_input = now;
        }
        None
    }

    /// Activity the OS cannot see (own speaking in a call, a sent message).
    pub fn activity(&mut self, now: Instant) -> Option<bool> {
        self.last_activity = Some(now);
        self.input(now)
    }

    /// One poll: `system_idle` is the OS's idle time, `None` when it cannot
    /// say. Returns the away state to report (every poll reports it, so a
    /// session that missed one catches up).
    pub fn poll(&mut self, now: Instant, system_idle: Option<Duration>) -> bool {
        let since_activity = self
            .last_activity
            .map_or(Duration::MAX, |t| now.saturating_duration_since(t));
        // A keystroke here while the OS read was out is newer than that
        // read, and a user talking in a call with hands off the keyboard
        // has an old OS idle time but is not away.
        let since_input = now.saturating_duration_since(self.last_input);
        let idle = system_idle
            .map_or(since_input, |os| os.min(since_input))
            .min(since_activity);
        self.away = idle >= self.delay;
        self.away
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: Duration = Duration::from_secs(60);

    #[test]
    fn the_os_idle_time_decides_and_input_brings_the_user_back_at_once() {
        let t0 = Instant::now();
        let mut w = AwayWatch::new(t0);
        // Working in another app: our window saw nothing for 20 minutes but
        // the OS saw input a minute ago.
        assert!(!w.poll(t0 + 20 * MIN, Some(MIN)));
        assert!(w.poll(t0 + 21 * MIN, Some(11 * MIN)));
        assert_eq!(w.input(t0 + 21 * MIN), Some(false));
        assert!(!w.is_away());
        assert_eq!(w.input(t0 + 21 * MIN), None, "already back");
        // A keystroke here while an OS read was out beats that read.
        assert!(!w.poll(t0 + 21 * MIN, Some(12 * MIN)));
    }

    #[test]
    fn without_the_os_our_own_input_counts_and_speaking_keeps_the_user_here() {
        let t0 = Instant::now();
        let mut w = AwayWatch::new(t0);
        w.input(t0 + 5 * MIN);
        assert!(!w.poll(t0 + 14 * MIN, None));
        assert!(w.poll(t0 + 15 * MIN, None));
        // Speaking in a call (no keyboard) while the OS reports a long idle.
        let mut w = AwayWatch::new(t0);
        w.activity(t0 + 30 * MIN);
        assert!(!w.poll(t0 + 31 * MIN, Some(31 * MIN)));
    }
}
