//! The status chosen on this computer, for every server, as this one has it.

use super::*;
use crate::warm::WarmStart;

impl PresenceOut {
    /// The sender of a session that starts from what the last run left.
    #[must_use]
    pub(crate) fn resumed(seed: Option<&WarmStart>) -> Self {
        seed.map_or_else(Self::default, |s| {
            Self::new(s.idle_chosen, s.status_timer).told_before(s.status_told)
        })
    }

    /// The last run left the server with the choice `told`.
    #[must_use]
    pub fn told_before(self, told: Option<i64>) -> Self {
        Self {
            chosen: ChosenStatus::after(told),
            ..self
        }
    }

    /// The last choice of this computer the server took (kept over a
    /// restart).
    #[must_use]
    pub fn told(&self, now: Instant) -> Option<i64> {
        let sent = self.sent.as_ref().is_some_and(|s| {
            let silent = s.status == UserStatus::Idle && now >= s.at + PRESENCE_GAP;
            !s.answered && !silent && brings_choice(&s.waiting)
        });
        let waits = sent || self.pending.as_ref().is_some_and(brings_choice);
        self.chosen.told(waits)
    }

    /// Whether nothing may pop up, chime or ring for this server.
    #[must_use]
    pub fn dnd(&self) -> bool {
        self.own() == Some(UserStatus::Dnd) || self.chosen.quiet()
    }

    /// Whether to tell the user that the server refused what they chose.
    pub fn take_refusal(&mut self) -> bool {
        self.chosen.take_refusal()
    }
}
