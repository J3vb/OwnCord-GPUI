//! The known tone this side sends and the measurement of what arrives.

use std::f64::consts::TAU;

use owncord_voice::app_sound::Block;
use owncord_voice::audio::{FRAME, SAMPLE_RATE};

/// Peak of the tone this side publishes (the web side's fake microphone
/// uses the same 8000).
pub const AMPLITUDE: f64 = 8000.0;

/// A steady sine at `hz`, cut into the 10 ms frames capture hands the track.
#[derive(Debug, Clone)]
pub struct ToneGen {
    hz: f64,
    n: u64,
}

impl ToneGen {
    /// A generator at `hz`.
    pub fn new(hz: f64) -> Self {
        Self { hz, n: 0 }
    }

    /// The next 10 ms frame. The phase is continuous across frames.
    pub fn next_frame(&mut self) -> [i16; FRAME] {
        let mut frame = [0_i16; FRAME];
        for s in &mut frame {
            let t = (self.n % u64::from(SAMPLE_RATE)) as f64 / f64::from(SAMPLE_RATE);
            *s = (AMPLITUDE * (TAU * self.hz * t).sin()).round() as i16;
            self.n += 1;
        }
        frame
    }
}

/// A steady tone on the left and another on the right, in blocks of 10 ms,
/// as the capture of an app gives them.
#[derive(Debug, Clone)]
pub struct StereoTone(ToneGen, ToneGen);

impl StereoTone {
    /// A generator at `left` and `right` Hz.
    pub fn new(left: f64, right: f64) -> Self {
        Self(ToneGen::new(left), ToneGen::new(right))
    }

    /// The next 10 ms, left and right in turn.
    pub fn next_block(&mut self) -> Block {
        let mut block = [0; FRAME * 2];
        let sides = self.0.next_frame().into_iter().zip(self.1.next_frame());
        let (pairs, _) = block.as_chunks_mut::<2>();
        for (pair, (left, right)) in pairs.iter_mut().zip(sides) {
            *pair = [left, right];
        }
        block
    }
}

/// What a window of received audio contains.
#[derive(Debug, Clone, PartialEq)]
pub struct ToneReport {
    /// Samples measured.
    pub samples: usize,
    /// Root mean square of the window (16-bit units).
    pub rms: f64,
    /// The strongest frequency from 100 Hz to 4 kHz, in 5 Hz steps; 0 for
    /// silence.
    pub dominant_hz: f64,
    /// The share of the window's power that sits at the expected frequency
    /// (about 1 for a clean tone, near 0 for noise or another tone).
    pub expected_share: f64,
}

/// Power of the sinusoid at `hz` in `x` (Goertzel): `A^2 / 2` for a sine of
/// amplitude `A` whose frequency fits a whole number of cycles in `x`.
pub fn tone_power(x: &[i16], hz: f64) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    let w = TAU * hz / f64::from(SAMPLE_RATE);
    let coeff = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for &v in x {
        let s0 = f64::from(v) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    let n = x.len() as f64;
    2.0 * power / (n * n)
}

/// Measures `x` against the tone the peer is expected to send.
pub fn analyze(x: &[i16], expected_hz: f64) -> ToneReport {
    if x.is_empty() {
        return ToneReport {
            samples: 0,
            rms: 0.0,
            dominant_hz: 0.0,
            expected_share: 0.0,
        };
    }
    let mean_square = x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / x.len() as f64;
    let rms = mean_square.sqrt();
    let mut best = (0.0_f64, 0.0_f64);
    let mut hz = 100.0;
    while hz <= 4000.0 {
        let p = tone_power(x, hz);
        if p > best.0 {
            best = (p, hz);
        }
        hz += 5.0;
    }
    ToneReport {
        samples: x.len(),
        rms,
        dominant_hz: if rms < 1.0 { 0.0 } else { best.1 },
        expected_share: if mean_square < 1.0 {
            0.0
        } else {
            tone_power(x, expected_hz) / mean_square
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn second(hz: f64) -> Vec<i16> {
        let mut g = ToneGen::new(hz);
        (0..100).flat_map(|_| g.next_frame()).collect()
    }

    #[test]
    fn a_generated_tone_measures_as_itself() {
        let r = analyze(&second(440.0), 440.0);
        assert_eq!(r.samples, 48_000);
        assert!((r.dominant_hz - 440.0).abs() <= 5.0, "{r:?}");
        assert!(r.expected_share > 0.95, "{r:?}");
        assert!((r.rms - AMPLITUDE / 2f64.sqrt()).abs() < 50.0, "{r:?}");
    }

    #[test]
    fn another_tone_is_not_the_expected_one() {
        let r = analyze(&second(660.0), 440.0);
        assert!((r.dominant_hz - 660.0).abs() <= 5.0, "{r:?}");
        assert!(r.expected_share < 0.05, "{r:?}");
    }

    #[test]
    fn silence_has_no_tone() {
        let r = analyze(&[0; 48_000], 440.0);
        assert_eq!((r.rms, r.dominant_hz, r.expected_share), (0.0, 0.0, 0.0));
        assert_eq!(analyze(&[], 440.0).samples, 0);
    }

    #[test]
    fn noise_has_no_dominant_share() {
        // A fixed pseudo-random sequence (xorshift): no tone stands out.
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let x: Vec<i16> = (0..48_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                ((state % 16_000) as i32 - 8_000) as i16
            })
            .collect();
        let r = analyze(&x, 440.0);
        assert!(r.expected_share < 0.01, "{r:?}");
    }

    #[test]
    fn the_phase_is_continuous_across_frames() {
        let mut g = ToneGen::new(440.0);
        let a = g.next_frame();
        let b = g.next_frame();
        let mut one = ToneGen::new(440.0);
        let joined: Vec<i16> = (0..2).flat_map(|_| one.next_frame()).collect();
        assert_eq!(&joined[..FRAME], &a[..]);
        assert_eq!(&joined[FRAME..], &b[..]);
    }
}
