//! What one connection's reader heard, and when, so a silent connection is
//! told from one that still answers; and how long the server was away.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::time::Instant;

use crate::session::{AttemptCtx, Task};

/// Counts and times the frames of one connection. The reader writes it, the
/// session reads it.
#[derive(Debug)]
pub(in crate::session) struct Heard {
    base: Instant,
    last_ms: AtomicU64,
    frames: AtomicU64,
}

impl Heard {
    pub(in crate::session) fn new(base: Instant) -> Self {
        Self {
            base,
            last_ms: AtomicU64::new(0),
            frames: AtomicU64::new(0),
        }
    }

    /// The reader got something.
    pub(in crate::session) fn note(&self) {
        let ms = Instant::now()
            .saturating_duration_since(self.base)
            .as_millis();
        self.last_ms
            .store(u64::try_from(ms).unwrap_or(u64::MAX), Ordering::Release);
        self.frames.fetch_add(1, Ordering::AcqRel);
    }

    /// When the last frame came (at first, when the connection began).
    pub(in crate::session) fn last(&self) -> Instant {
        self.base + Duration::from_millis(self.last_ms.load(Ordering::Acquire))
    }

    /// How many frames came so far.
    pub(in crate::session) fn frames(&self) -> u64 {
        self.frames.load(Ordering::Acquire)
    }
}

/// The server was asked for a sign of life.
#[derive(Debug, Clone, Copy)]
pub(in crate::session) struct Probe {
    /// The frames that had come when it was asked: one more is the answer.
    asked_at: u64,
    deadline: Instant,
}

impl Probe {
    /// Asks now. An older question without an answer keeps its deadline; an
    /// answered one has none left.
    pub(in crate::session) fn ask(old: Option<Self>, heard: &Heard, deadline: Instant) -> Self {
        let waiting = old.and_then(|p| p.waits_until(heard));
        Self {
            asked_at: heard.frames(),
            deadline: waiting.map_or(deadline, |d| d.min(deadline)),
        }
    }

    /// Until when the answer may still come; `None` once it did.
    pub(in crate::session) fn waits_until(&self, heard: &Heard) -> Option<Instant> {
        (heard.frames() == self.asked_at).then_some(self.deadline)
    }

    /// The time to answer has passed, with an answer or without.
    pub(in crate::session) fn is_over(&self) -> bool {
        Instant::now() >= self.deadline
    }
}

impl Task {
    /// Notes when the server was last heard. Not before this attempt told the
    /// orchestrator that it is back, which counts the absence from here; nor
    /// just after the PC slept, when a frame can still be from before that.
    pub(in crate::session) fn note_heard(&mut self, ctx: &AttemptCtx) {
        let now = self.clock.now_ms();
        let since_tick = Duration::from_millis(now.saturating_sub(ctx.last_tick_wall));
        let awake = since_tick <= self.cfg.heartbeat + self.cfg.wake_gap
            && ctx.probe.is_none_or(|p| p.is_over());
        if awake && !self.marks_held {
            self.heard_ms = Some(now);
        }
    }

    /// How long the server was not heard, time asleep included.
    pub(in crate::session) fn away(&self) -> Duration {
        self.heard_ms.map_or(Duration::ZERO, |heard| {
            Duration::from_millis(self.clock.now_ms().saturating_sub(heard))
        })
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;

    const LATER: Duration = Duration::from_secs(60);
    const WAIT: Duration = Duration::from_secs(15);

    #[tokio::test(start_paused = true)]
    async fn an_answered_question_leaves_no_deadline_for_the_next_one() {
        let heard = Heard::new(Instant::now());
        heard.note();
        let first = Probe::ask(None, &heard, Instant::now() + WAIT);
        assert_eq!(first.waits_until(&heard), Some(Instant::now() + WAIT));
        // In the same moment: a server next door answers in no time.
        heard.note();
        assert_eq!(first.waits_until(&heard), None);

        tokio::time::sleep(LATER).await;
        let second = Probe::ask(Some(first), &heard, Instant::now() + WAIT);
        assert_eq!(second.waits_until(&heard), Some(Instant::now() + WAIT));
    }

    #[tokio::test(start_paused = true)]
    async fn asking_again_does_not_extend_a_wait() {
        let heard = Heard::new(Instant::now());
        let first = Probe::ask(None, &heard, Instant::now() + WAIT);
        let until = first.waits_until(&heard);
        tokio::time::sleep(Duration::from_secs(4)).await;
        let second = Probe::ask(Some(first), &heard, Instant::now() + WAIT);
        assert_eq!(second.waits_until(&heard), until);
    }
}
