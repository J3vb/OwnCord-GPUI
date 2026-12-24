//! When the waiting change may go out, and as which frame.

use super::*;

impl PresenceOut {
    fn send_at(&self, now: Instant) -> Option<Instant> {
        self.pending.as_ref()?;
        self.own()?;
        let window = self.last_sent.map_or(now, |t| t + PRESENCE_GAP);
        Some(self.retry_at.map_or(window, |r| window.max(r)))
    }

    /// When [`Self::take_due`] has something to do, `None` when nothing
    /// waits. A time in the past means now.
    pub fn due_at(&self, now: Instant) -> Option<Instant> {
        let settle = self
            .sent
            .as_ref()
            .filter(|s| !s.answered && s.other.is_some())
            .map(|s| s.at + PRESENCE_GAP);
        self.send_at(now).into_iter().chain(settle).min()
    }

    /// Takes the waiting change when it is due, as the frame to write.
    pub fn take_due(&mut self, now: Instant, now_ms: i64) -> Option<(Waiting, PresenceUpdate)> {
        self.expire(now);
        if self.send_at(now)? > now {
            return None;
        }
        let own = self.own()?;
        let waiting = self.pending.take()?;
        let change = &waiting.change;
        let text = change.custom_status.as_deref().unwrap_or_default();
        let clear_in = change.clear_at_ms.filter(|_| !text.is_empty()).map(|at| {
            let seconds = at.saturating_sub(now_ms).saturating_add(999) / 1000;
            seconds.clamp(*CLEAR_IN.start(), *CLEAR_IN.end())
        });
        let frame = PresenceUpdate {
            status: change.status.unwrap_or(own),
            custom_status: change.custom_status.clone(),
            custom_status_expires_in: clear_in,
        };
        Some((waiting, frame))
    }
}
