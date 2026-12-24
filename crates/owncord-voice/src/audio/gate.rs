//! The voice gate: decides per 10 ms frame whether the microphone is open.
//!
//! Ported from J3vb/OwnCord `Client/src-tauri/src/native_voice/capture.rs`
//! (`VoiceGate`) and `Client/src/lib/voice/gateScale.ts` (AGPL-3.0): the
//! same timing, hysteresis, speech rule and slider scale. New here: a gate
//! that just started is open but lights no ring until it heard speech.

use super::noise_floor::from_db;

/// Quiet frames before an open gate closes.
const HOLD: u32 = 50;
/// Frames at the threshold before a closed gate opens.
const ATTACK: u32 = 3;
/// Frames a new gate stays open whatever it hears.
const GRACE: u32 = 50;
/// An open gate counts a frame as quiet only this far below the threshold,
/// so the quieter stretches of a word do not close it.
const HYSTERESIS_DB: f32 = 6.0;
/// RNNoise's probability that a frame is a voice: from the first on it
/// counts toward opening, under the second toward closing.
const SPEECH_OPEN: f32 = 0.5;
const SPEECH_CLOSE: f32 = 0.15;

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

/// The gate on one capture stream.
#[derive(Debug)]
pub(crate) struct VoiceGate {
    /// The levels (RMS, 0 to 1) that open and close the gate.
    open_at: f32,
    close_at: f32,
    grace: u32,
    silent: u32,
    /// Counts up on a voiced frame and down on another one, so a single dip
    /// inside an onset does not start the attack over.
    speech: u32,
    closed: bool,
    /// Speech was heard since the gate started.
    heard: bool,
}

impl VoiceGate {
    /// A gate that starts open, with its threshold at `db` dBFS.
    pub(crate) fn new(db: f32) -> Self {
        let mut gate = Self {
            open_at: 0.0,
            close_at: 0.0,
            grace: 0,
            silent: 0,
            speech: 0,
            closed: false,
            heard: false,
        };
        gate.retune(db);
        gate
    }

    /// Closes it, also one that just started: it opens on speech.
    pub(crate) fn close(&mut self) {
        self.grace = GRACE;
        self.silent = 0;
        self.speech = 0;
        self.closed = true;
    }

    /// Moves the threshold; the gate keeps its state and counts.
    pub(crate) fn retune(&mut self, db: f32) {
        self.open_at = from_db(db);
        self.close_at = from_db(db - HYSTERESIS_DB);
    }

    /// Whether the speaking ring is lit: the gate is open for speech, not
    /// only because it just started.
    pub(crate) fn speaking(&self) -> bool {
        !self.closed && self.heard
    }

    /// For how many frames it has heard nothing while it is open.
    pub(crate) fn quiet(&self) -> u32 {
        self.silent
    }

    /// Takes one frame's level and RNNoise's speech probability; returns
    /// whether the gate is open for it.
    pub(crate) fn update(&mut self, rms: f32, probability: f32) -> bool {
        let voiced = rms >= self.open_at && probability >= SPEECH_OPEN;
        if self.closed || !self.heard {
            self.speech = if voiced {
                self.speech + 1
            } else {
                self.speech.saturating_sub(1)
            };
            if self.speech >= ATTACK {
                self.speech = 0;
                self.silent = 0;
                self.closed = false;
                self.heard = true;
            }
        }
        if self.grace < GRACE {
            self.grace += 1;
        } else if !self.closed {
            if rms < self.close_at || probability < SPEECH_CLOSE {
                self.silent += 1;
            } else {
                self.silent = 0;
            }
            if self.silent >= HOLD {
                self.silent = 0;
                self.speech = 0;
                self.closed = true;
            }
        }
        !self.closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOUD: f32 = 0.1;
    const QUIET: f32 = 0.001;

    /// `n` frames; how many of them were open.
    fn feed(gate: &mut VoiceGate, n: u32, rms: f32, probability: f32) -> u32 {
        (0..n)
            .map(|_| u32::from(gate.update(rms, probability)))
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
    fn a_new_gate_is_open_without_a_ring_and_closes_when_nobody_speaks() {
        let mut gate = VoiceGate::new(-40.0);
        assert_eq!(feed(&mut gate, GRACE + HOLD - 1, QUIET, 0.0), 99);
        assert!(!gate.speaking());
        assert_eq!(feed(&mut gate, 10, QUIET, 0.0), 0);
        assert!(!gate.speaking());
        assert_eq!(feed(&mut gate, 10, LOUD, 0.9), 8);
        assert!(gate.speaking());
        // Speech within the grace lights the ring at once.
        let mut gate = VoiceGate::new(-40.0);
        feed(&mut gate, ATTACK, LOUD, 0.9);
        assert!(gate.speaking());
    }

    #[test]
    fn a_loud_sound_that_is_no_voice_does_not_open_it_and_a_soft_tail_stays() {
        let mut gate = VoiceGate::new(-40.0);
        feed(&mut gate, GRACE + HOLD, QUIET, 0.0);
        assert_eq!(feed(&mut gate, 100, LOUD, 0.3), 0);
        feed(&mut gate, ATTACK, LOUD, 0.9);
        // 4 dB under the threshold: not enough to open, enough to stay.
        assert_eq!(feed(&mut gate, 200, from_db(-44.0), 0.3), 200);
        assert_eq!(feed(&mut gate, HOLD, from_db(-47.0), 0.9), HOLD - 1);
        assert_eq!(feed(&mut gate, 10, from_db(-44.0), 0.9), 0);
        // Another threshold keeps the state.
        gate.retune(-50.0);
        assert_eq!(feed(&mut gate, ATTACK, from_db(-44.0), 0.9), 1);
    }

    #[test]
    fn a_gate_that_was_closed_opens_on_speech_only() {
        let mut gate = VoiceGate::new(-40.0);
        gate.close();
        assert_eq!(feed(&mut gate, 100, LOUD, 0.3), 0);
        assert_eq!(feed(&mut gate, ATTACK, LOUD, 0.9), 1);
        assert!(gate.speaking());
    }

    #[test]
    fn one_dip_does_not_start_the_attack_over() {
        let mut gate = VoiceGate::new(-40.0);
        feed(&mut gate, GRACE + HOLD, QUIET, 0.0);
        feed(&mut gate, 2, LOUD, 0.9);
        feed(&mut gate, 1, QUIET, 0.9);
        assert_eq!(feed(&mut gate, 2, LOUD, 0.9), 1);
    }
}
