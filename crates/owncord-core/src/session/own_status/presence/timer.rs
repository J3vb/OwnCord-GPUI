//! The times a status or a custom status ends at.

use super::*;
use owncord_proto::payloads::UserStatus;
use std::time::Duration;
use tokio::time::Instant;

impl PresenceOut {
    /// When the custom status `text` clears, Unix ms.
    #[must_use]
    pub fn clears_at(&self, text: Option<&str>) -> Option<i64> {
        let (known, at) = self.clears.as_ref()?;
        (text == Some(known)).then_some(*at)
    }

    /// `auth_ok` said when the custom status `text` clears.
    pub fn clears(&mut self, text: Option<String>, at_ms: Option<i64>) {
        self.clears = text.zip(at_ms);
    }

    /// When to call [`Self::end_timer`]: now, or at the latest in
    /// [`TIMER_LOOK`].
    #[must_use]
    pub fn timer_at(&self, now: Instant, now_ms: i64) -> Option<Instant> {
        self.server?;
        let ends = self.timer.map(|t| t.until_ms).into_iter();
        let until_ms = ends.chain(self.chosen.quiet_until()).min()?;
        let left = until_ms.saturating_sub(now_ms).max(0);
        let left = Duration::from_millis(left.unsigned_abs());
        Some(now + left.min(TIMER_LOOK))
    }

    /// Goes back to Online when the time of the status in force is up.
    pub fn end_timer(&mut self, now_ms: i64) {
        self.chosen.end_quiet(now_ms);
        if self.server.is_some() && self.timer.is_some_and(|t| t.until_ms <= now_ms) {
            self.set(PresenceChange {
                status: Some(UserStatus::Online),
                ..PresenceChange::default()
            });
        }
    }
}
