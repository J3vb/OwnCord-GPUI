//! Automatic input sensitivity: a noise-floor estimate over the gate's
//! level reports, a voice-level estimate over the reports the gate let
//! through, and the gate threshold placed between the two.
//!
//! Ported from J3vb/OwnCord `Client/src/lib/voice/noiseFloor.ts`
//! (AGPL-3.0), with the same constants. The clock is the capture's own
//! frame count, not the wall clock.
//!
//! The floor is the quietest level of the last [`WINDOW`]: a quieter level
//! lowers it at once, a louder room lifts it once the quiet stretches age
//! out. Speech cannot carry it, since one pause between words in the window
//! reaches the room's own level. Steady music or a fan does become the
//! floor: the user talks over it.
//!
//! The threshold starts a margin above the floor. Once the user has spoken
//! for a while it moves halfway up toward a margin below their voice, so a
//! breath or a keyboard that clears the floor does not open the gate. The
//! voice estimate counts only after enough reports (one thump cannot park
//! the gate above a voice that then never reaches it) and sinks slowly
//! while nothing feeds it, so a voice that turns quieter is heard again.

use std::collections::VecDeque;

/// The gate threshold's margin above the noise floor.
const MARGIN_DB: f32 = 10.0;
/// The margin the threshold keeps below the voice, so soft consonants and
/// word tails still pass.
const SPEECH_MARGIN_DB: f32 = 15.0;
/// The lowest automatic threshold: suppressed near-silence must not park
/// the gate where breathing opens it.
const MIN_DB: f32 = -55.0;
/// The highest one (0.05 RMS): a loud room never pushes the gate above
/// ordinary speech.
pub(crate) const MAX_DB: f32 = -26.020_6;

/// Milliseconds one quietest-level stretch covers.
const SUBWINDOW: u64 = 1_000;
/// Milliseconds within which a rising floor is followed.
const WINDOW: u64 = 3_000;
/// Milliseconds of levels needed before the first estimate.
const WARMUP: u64 = 1_000;
/// Milliseconds ignored after the input volume moved, while it ramps.
const SETTLE: u64 = 200;
/// A smaller move than this is not passed on.
const MOVE_DB: f32 = 1.0;
/// A report this far above the threshold is the voice, not the room.
const SPEECH_ABOVE_DB: f32 = 6.0;
/// One report's weight in the voice level: about a second of speech at 20
/// reports a second.
const SPEECH_ALPHA: f32 = 0.05;
/// Reports the voice level needs before it moves the threshold: half a
/// second of speech.
const SPEECH_MIN_REPORTS: u32 = 10;
/// The voice level sinks this long (ms) after the last report that fed it.
const SPEECH_DECAY_AFTER: u64 = 2_000;
/// How far it sinks per report once it does (1.5 dB/s).
const SPEECH_DECAY_DB: f32 = 0.075;
/// At or below this RMS a report is digital silence (a stopped capture, the
/// input volume at 0), not the room: it must not become the floor.
const SILENCE_RMS: f32 = 1e-5;

/// An RMS level (0 to 1) in dBFS.
pub(crate) fn to_db(rms: f32) -> f32 {
    20.0 * rms.max(1e-5).log10()
}

/// The RMS level of `db` dBFS.
pub(crate) fn from_db(db: f32) -> f32 {
    10_f32.powf(db / 20.0)
}

/// A closed stretch of the floor window.
#[derive(Debug, Clone, Copy)]
struct Stretch {
    start: u64,
    min_db: f32,
}

/// The estimate of one capture. Times are milliseconds of captured audio.
#[derive(Debug)]
pub(crate) struct NoiseFloor {
    closed: VecDeque<Stretch>,
    open: Option<Stretch>,
    first_at: Option<u64>,
    skip_until: u64,
    speech_db: Option<f32>,
    speech_reports: u32,
    speech_at: u64,
    threshold_db: f32,
}

impl NoiseFloor {
    /// Starts at `seed_db`, the threshold until the first estimate: a
    /// capture that reopened passes its predecessor's.
    pub(crate) fn new(seed_db: Option<f32>) -> Self {
        Self {
            closed: VecDeque::new(),
            open: None,
            first_at: None,
            skip_until: 0,
            speech_db: None,
            speech_reports: 0,
            speech_at: 0,
            threshold_db: seed_db.unwrap_or(MAX_DB).clamp(MIN_DB, MAX_DB),
        }
    }

    /// The threshold the gate should run at, in dBFS.
    pub(crate) fn threshold_db(&self) -> f32 {
        self.threshold_db
    }

    /// Forgets the floor and the voice after the input volume moved: the
    /// levels behind the old one say nothing about the new. The threshold
    /// holds until the new levels were heard for the warm-up.
    pub(crate) fn reset(&mut self, now: u64) {
        *self = Self {
            skip_until: now.saturating_add(SETTLE),
            ..Self::new(Some(self.threshold_db))
        };
    }

    /// Takes one level report. Returns the new threshold (dBFS) when it
    /// moved enough to pass on.
    pub(crate) fn push(&mut self, rms: f32, now: u64) -> Option<f32> {
        // Written so a NaN counts as silence.
        let heard = rms > SILENCE_RMS;
        if !heard || now < self.skip_until {
            return None;
        }
        let db = to_db(rms);
        let first = *self.first_at.get_or_insert(now);
        let floor_db = self.floor(db, now);
        if now.saturating_sub(first) < WARMUP {
            return None;
        }
        self.learn_voice(db, now);
        self.settle(floor_db)
    }

    /// Folds a level into the window and returns the window's quietest.
    fn floor(&mut self, db: f32, now: u64) -> f32 {
        let mut open = match self.open {
            Some(open) if now.saturating_sub(open.start) < SUBWINDOW => open,
            old => {
                self.closed.extend(old);
                Stretch {
                    start: now,
                    min_db: f32::INFINITY,
                }
            }
        };
        open.min_db = open.min_db.min(db);
        self.open = Some(open);
        while self
            .closed
            .front()
            .is_some_and(|s| s.start.saturating_add(WINDOW) <= now)
        {
            self.closed.pop_front();
        }
        self.closed
            .iter()
            .fold(open.min_db, |min, s| min.min(s.min_db))
    }

    fn learn_voice(&mut self, db: f32, now: u64) {
        if db >= self.threshold_db + SPEECH_ABOVE_DB {
            self.speech_db = Some(
                self.speech_db
                    .map_or(db, |level| level + SPEECH_ALPHA * (db - level)),
            );
            self.speech_reports = self.speech_reports.saturating_add(1);
            self.speech_at = now;
        } else if let Some(level) = self.speech_db.as_mut()
            && now.saturating_sub(self.speech_at) > SPEECH_DECAY_AFTER
        {
            *level = (*level - SPEECH_DECAY_DB).max(MIN_DB);
        }
    }

    /// Places the threshold between the floor and the voice.
    fn settle(&mut self, floor_db: f32) -> Option<f32> {
        let low = (floor_db + MARGIN_DB).max(MIN_DB);
        let high = self
            .speech_db
            .filter(|_| self.speech_reports >= SPEECH_MIN_REPORTS)
            .map_or(low, |voice| voice - SPEECH_MARGIN_DB);
        let next = (low + ((high - low) / 2.0).max(0.0)).clamp(MIN_DB, MAX_DB);
        if (next - self.threshold_db).abs() < MOVE_DB {
            return None;
        }
        self.threshold_db = next;
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: u64 = 50;

    struct Room {
        floor: NoiseFloor,
        now: u64,
    }

    impl Room {
        fn new(seed: Option<f32>) -> Self {
            Self {
                floor: NoiseFloor::new(seed),
                now: 0,
            }
        }

        /// `ms` of reports at `db`.
        fn hear(&mut self, db: f32, ms: u64) -> f32 {
            for _ in 0..ms / REPORT {
                self.floor.push(from_db(db), self.now);
                self.now += REPORT;
            }
            self.floor.threshold_db()
        }
    }

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() <= MOVE_DB, "{a} is not near {b}");
    }

    #[test]
    fn it_starts_strict_and_settles_a_margin_above_the_room() {
        let mut r = Room::new(None);
        near(r.hear(-50.0, 900), MAX_DB);
        near(r.hear(-50.0, 400), -40.0);
        // Never below the lowest or above the highest.
        near(r.hear(-80.0, 200), MIN_DB);
        let mut r = Room::new(None);
        near(r.hear(-20.0, 5_000), MAX_DB);
    }

    #[test]
    fn a_louder_room_is_followed_within_the_window_and_a_quieter_one_at_once() {
        let mut r = Room::new(None);
        r.hear(-60.0, 3_000);
        near(r.floor.threshold_db(), -50.0);
        near(r.hear(-45.0, 1_500), -50.0);
        near(r.hear(-45.0, 3_000), -35.0);
        near(r.hear(-60.0, 100), -50.0);
    }

    #[test]
    fn speech_with_pauses_lifts_the_threshold_halfway_and_a_thump_does_not() {
        let mut r = Room::new(None);
        r.hear(-60.0, 2_000);
        // Under half a second: a thump.
        r.hear(-10.0, 300);
        near(r.hear(-60.0, 100), -50.0);
        let mut r = Room::new(None);
        r.hear(-60.0, 2_000);
        for _ in 0..6 {
            r.hear(-20.0, 600);
            r.hear(-60.0, 200);
        }
        // Halfway between -50 and -20 - 15.
        near(r.floor.threshold_db(), -42.5);
        // Nobody speaks for a while: back toward the floor's margin.
        near(r.hear(-60.0, 40_000), -50.0);
    }

    #[test]
    fn silence_is_not_the_room_and_a_volume_change_starts_over_from_the_threshold() {
        let mut r = Room::new(Some(-40.0));
        near(r.hear(-200.0, 5_000), -40.0);
        assert!(r.floor.first_at.is_none());
        r.hear(-60.0, 2_000);
        near(r.floor.threshold_db(), -50.0);
        r.floor.reset(r.now);
        // The ramp's levels are not heard, then the warm-up holds.
        near(r.hear(-30.0, 1_100), -50.0);
        near(r.hear(-40.0, 1_000), -30.0);
        assert_eq!(r.floor.push(f32::NAN, r.now), None);
    }
}
