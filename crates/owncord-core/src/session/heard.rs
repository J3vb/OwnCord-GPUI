//! What one connection's reader heard, and when, so a silent connection is
//! told from one that still answers.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::time::Instant;

/// Counts and times the frames of one connection. The reader writes it, the
/// session reads it.
#[derive(Debug)]
pub(super) struct Heard {
    base: Instant,
    last_ms: AtomicU64,
    frames: AtomicU64,
}

impl Heard {
    pub(super) fn new(base: Instant) -> Self {
        Self {
            base,
            last_ms: AtomicU64::new(0),
            frames: AtomicU64::new(0),
        }
    }

    /// The reader got something.
    pub(super) fn note(&self) {
        let ms = Instant::now()
            .saturating_duration_since(self.base)
            .as_millis();
        self.last_ms
            .store(u64::try_from(ms).unwrap_or(u64::MAX), Ordering::Release);
        self.frames.fetch_add(1, Ordering::AcqRel);
    }

    /// When the last frame came (at first, when the connection began).
    pub(super) fn last(&self) -> Instant {
        self.base + Duration::from_millis(self.last_ms.load(Ordering::Acquire))
    }

    /// How many frames came so far.
    pub(super) fn frames(&self) -> u64 {
        self.frames.load(Ordering::Acquire)
    }
}

/// The server was asked for a sign of life.
#[derive(Debug, Clone, Copy)]
pub(super) struct Probe {
    /// The frames that had come when it was asked: one more is the answer.
    asked_at: u64,
    deadline: Instant,
}

impl Probe {
    /// Asks now. An older question without an answer keeps its deadline; an
    /// answered one has none left.
    pub(super) fn ask(old: Option<Self>, heard: &Heard, deadline: Instant) -> Self {
        let waiting = old.and_then(|p| p.waits_until(heard));
        Self {
            asked_at: heard.frames(),
            deadline: waiting.map_or(deadline, |d| d.min(deadline)),
        }
    }

    /// Until when the answer may still come; `None` once it did.
    pub(super) fn waits_until(&self, heard: &Heard) -> Option<Instant> {
        (heard.frames() == self.asked_at).then_some(self.deadline)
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
