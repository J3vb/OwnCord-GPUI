//! The voice gate: decides per 10 ms frame whether the microphone is open.
//!
//! Ported from J3vb/OwnCord `Client/public/vad-worklet.js` (its gate with the
//! speech models) and `Client/src/lib/voice/gateScale.ts` (AGPL-3.0): the same
//! timing, hysteresis and slider scale.

use super::noise_floor::from_db;

/// Verdicts in a row (each of 32 ms) that hear a voice before a closed gate
/// opens.
const ATTACK: u32 = 2;
/// Verdicts without a voice before an open gate closes: 250 ms of silence and
/// a tail of 150 ms.
const HOLD: u32 = 13;
/// A voice holds an open gate down to this far below the threshold, so the
/// quieter stretches of a word do not close it.
const HYSTERESIS_DB: f32 = 6.0;
/// A frame this far below the threshold is part of a pause.
const PAUSE_DB: f32 = 9.0;

/// The slider's scale, linear in decibels: its level at 0 and at 100.
const SLIDER_TOP_DB: f32 = -10.0;
const SLIDER_BOTTOM_DB: f32 = -70.0;

/// The threshold (dBFS) of slider position `sensitivity`; `None` at 100: no
/// gate runs.
pub(crate) fn slider_db(sensitivity: u8) -> Option<f32> {
    (sensitivity < 100).then(|| {
        SLIDER_TOP_DB - f32::from(sensitivity) / 100.0 * (SLIDER_TOP_DB - SLIDER_BOTTOM_DB)
    })
}

/// The gate on one capture stream. It starts closed.
#[derive(Debug)]
pub(crate) struct VoiceGate {
    /// The levels (RMS, 0 to 1) that open the gate, hold it, and end a pause.
    open_at: f32,
    hold_at: f32,
    pause_at: f32,
    /// The loudest frame since the last verdict.
    peak: f32,
    /// Verdicts in a row that heard a voice, up to [`ATTACK`], and the loudest
    /// frame among them.
    voiced: u32,
    loudest: f32,
    /// Verdicts since one held the open gate.
    silent: u32,
    /// Frames of the pause an open gate is in.
    quiet: u32,
    open: bool,
}

impl VoiceGate {
    /// A closed gate with its threshold at `db` dBFS.
    pub(crate) fn new(db: f32) -> Self {
        let mut gate = Self {
            open_at: 0.0,
            hold_at: 0.0,
            pause_at: 0.0,
            peak: 0.0,
            voiced: 0,
            loudest: 0.0,
            silent: 0,
            quiet: 0,
            open: false,
        };
        gate.retune(db);
        gate
    }

    /// Moves the threshold; the gate keeps its state and counts.
    pub(crate) fn retune(&mut self, db: f32) {
        self.open_at = from_db(db);
        self.hold_at = from_db(db - HYSTERESIS_DB);
        self.pause_at = from_db(db - PAUSE_DB);
    }

    /// The level that opens it.
    pub(crate) fn opens_at(&self) -> f32 {
        self.open_at
    }

    /// For how many frames it has heard nothing while it is open.
    pub(crate) fn quiet(&self) -> u32 {
        self.quiet
    }

    /// Takes one frame's level, and with the last frame of every 32 ms whether
    /// they held a voice; returns whether the gate is open for it.
    pub(crate) fn update(&mut self, rms: f32, voice: Option<bool>) -> bool {
        self.peak = self.peak.max(rms);
        if let Some(voice) = voice {
            self.judge(voice);
            // The frame can reach into the next 32 ms.
            self.peak = rms;
        }
        self.quiet = if self.open && self.voiced == 0 && rms < self.pause_at {
            self.quiet.saturating_add(1)
        } else {
            0
        };
        self.open
    }

    fn judge(&mut self, voice: bool) {
        if voice {
            self.voiced = ATTACK.min(self.voiced + 1);
            self.loudest = self.loudest.max(self.peak);
        } else {
            self.voiced = 0;
            self.loudest = 0.0;
        }
        if !self.open {
            self.open = self.voiced == ATTACK && self.loudest >= self.open_at;
            self.silent = 0;
        } else if voice && self.peak >= self.hold_at {
            self.silent = 0;
        } else {
            self.silent += 1;
            if self.silent >= HOLD {
                self.voiced = 0;
                self.loudest = 0.0;
                self.open = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOUD: f32 = 0.1;
    const QUIET: f32 = 0.001;

    /// `n` verdicts, each after three frames; how many left the gate open.
    fn feed(gate: &mut VoiceGate, n: u32, rms: f32, voice: bool) -> u32 {
        (0..n)
            .map(|_| {
                gate.update(rms, None);
                gate.update(rms, None);
                u32::from(gate.update(rms, Some(voice)))
            })
            .sum()
    }

    #[test]
    fn the_slider_is_linear_in_decibels_and_its_top_is_no_gate() {
        assert_eq!(slider_db(0), Some(-10.0));
        assert_eq!(slider_db(50), Some(-40.0));
        assert!(slider_db(99).is_some_and(|db| db > -70.0));
        assert_eq!(slider_db(100), None);
    }

    #[test]
    fn only_a_voice_opens_it_and_only_one_that_is_loud_enough() {
        let mut gate = VoiceGate::new(-40.0);
        assert_eq!(feed(&mut gate, 100, LOUD, false), 0, "a loud noise");
        feed(&mut gate, 1, QUIET, false);
        assert_eq!(feed(&mut gate, 100, from_db(-41.0), true), 0, "a whisper");
        feed(&mut gate, 1, QUIET, false);
        assert_eq!(feed(&mut gate, 10, LOUD, true), 9, "the second verdict");
    }

    /// Edge case: one verdict by mistake between two that hear nothing.
    #[test]
    fn two_verdicts_in_a_row_open_it() {
        let mut gate = VoiceGate::new(-40.0);
        for _ in 0..10 {
            assert_eq!(feed(&mut gate, 1, LOUD, true), 0);
            assert_eq!(feed(&mut gate, 1, LOUD, false), 0);
        }
    }

    #[test]
    fn a_soft_tail_holds_it_and_a_noise_does_not() {
        let mut gate = VoiceGate::new(-40.0);
        feed(&mut gate, ATTACK, LOUD, true);
        // 4 dB under the threshold: not enough to open, enough to stay.
        assert_eq!(feed(&mut gate, 50, from_db(-44.0), true), 50);
        assert_eq!(feed(&mut gate, 20, LOUD, false), HOLD - 1, "typing");
        feed(&mut gate, ATTACK, LOUD, true);
        // The first of these still has the end of the loud one in it.
        assert_eq!(feed(&mut gate, 20, from_db(-47.0), true), HOLD);
        assert_eq!(feed(&mut gate, 10, from_db(-44.0), true), 0);
        // Another threshold keeps the state.
        gate.retune(-50.0);
        assert_eq!(feed(&mut gate, 1, from_db(-44.0), true), 1);
    }

    #[test]
    fn a_pause_counts_only_the_frames_without_a_voice() {
        let mut gate = VoiceGate::new(-40.0);
        feed(&mut gate, 2, QUIET, false);
        assert_eq!(gate.quiet(), 0, "closed");
        feed(&mut gate, ATTACK, LOUD, true);
        gate.update(QUIET, None);
        assert_eq!(gate.quiet(), 0, "the last verdict heard a voice");
        feed(&mut gate, 3, QUIET, false);
        assert_eq!(gate.quiet(), 7);
        gate.update(LOUD, None);
        assert_eq!(gate.quiet(), 0);
    }
}
