//! Reports this client's own speaking ring to the call (`voice_speak`), so
//! the others see the ring the speaker's own voice gate decides.
//!
//! Ported from J3vb/OwnCord `Client/src/features/voice/ringAnnouncer.ts`
//! and `Client/src/lib/voice/ringAnnounce.ts` (AGPL-3.0): a report goes out
//! when the ring changes and again every second while it is lit; silence is
//! never repeated, and a call that has heard nothing is told only once the
//! ring lights. Without a gate there is no verdict (`None`) and nothing is
//! sent: listeners use the media server's speaker detection.

use std::time::Duration;

use tokio::time::Instant;

/// A lit ring is reported again this often.
pub(crate) const RING_REPEAT: Duration = Duration::from_secs(1);

/// The ring state of one call: what it was told, and when a lit ring is
/// due again.
#[derive(Debug, Default)]
pub(crate) struct RingAnnouncer {
    /// The last report; `None` before the first one.
    told: Option<Option<bool>>,
    repeat_at: Option<Instant>,
}

impl RingAnnouncer {
    /// When a lit ring is due again.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.repeat_at
    }

    /// The ring is now `state` (`None`: no verdict of this client's own);
    /// `repeat` when the repeat timer fired. Returns the report to send: a
    /// ring, or `None` for "no verdict any more".
    pub(crate) fn update(
        &mut self,
        state: Option<bool>,
        now: Instant,
        repeat: bool,
    ) -> Option<Option<bool>> {
        if state == Some(true) {
            if repeat || self.repeat_at.is_none() {
                self.repeat_at = Some(now + RING_REPEAT);
            }
        } else {
            self.repeat_at = None;
        }
        let news = match (state, self.told) {
            (Some(true), _) if repeat => true,
            // A call that has heard nothing, or "no verdict", assumes
            // silence: only a lit ring is news to it.
            (state, None | Some(None)) => state == Some(true),
            (state, Some(told)) => state != told,
        };
        if !news {
            return None;
        }
        self.told = Some(state);
        Some(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_lit_ring_opens_and_silence_is_never_repeated() {
        let t = Instant::now();
        let mut r = RingAnnouncer::default();
        assert_eq!(r.update(None, t, false), None);
        assert_eq!(r.update(Some(false), t, false), None);
        assert_eq!(r.update(Some(true), t, false), Some(Some(true)));
        assert_eq!(r.deadline(), Some(t + RING_REPEAT));
        assert_eq!(r.update(Some(true), t, false), None);
        assert_eq!(
            r.update(Some(true), t + RING_REPEAT, true),
            Some(Some(true))
        );
        assert_eq!(r.update(Some(false), t, false), Some(Some(false)));
        assert_eq!(r.deadline(), None);
        assert_eq!(r.update(Some(false), t, false), None);
    }

    #[test]
    fn a_gate_that_stops_deciding_hands_the_ring_back_once() {
        let t = Instant::now();
        let mut r = RingAnnouncer::default();
        for ring in [true, false] {
            assert_eq!(r.update(Some(true), t, false), Some(Some(true)));
            if !ring {
                assert_eq!(r.update(Some(false), t, false), Some(Some(false)));
            }
            assert_eq!(r.update(None, t, false), Some(None));
            assert_eq!(r.update(None, t, false), None);
            // As silence before the first report: only a lit ring is news.
            assert_eq!(r.update(Some(false), t, false), None);
        }
    }
}
