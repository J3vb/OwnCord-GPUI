//! Whether the microphone hears a voice: what lets the voice gate open, so
//! that a key, a click, breath or a fan does not, however loud it is.
//!
//! Ported from J3vb/OwnCord `Client/public/silero-vad-worker.js` (AGPL-3.0),
//! with its bars and its filter. Two models score each 32 ms, and it is a
//! voice when either says so. The memory of the first runs on from frame to
//! frame: right after a voice it knows a soft "hmm", after a silence it does
//! not. The second meets each sound that ends a silence with the same memory,
//! its rest state. From there a soft word is over its bar and a thump is under
//! it.

mod silero;

use silero::{SAMPLES, Silero};

/// Samples of one frame of the microphone: 10 ms at 48 kHz.
pub const FRAME: usize = 480;
/// Samples at 48 kHz of one scored frame.
const CAPTURED: usize = SAMPLES * 3;
/// The score that is a voice, for the first model and for the second. The
/// second has a strict bar too: fewer coughs and thumps are over it, and fewer
/// soft words.
const FIRST_BAR: f32 = 0.35;
const SECOND_BAR: f32 = 0.9;
const STRICT_SECOND_BAR: f32 = 0.95;
/// Quiet frames (half a second) after which the second model rests.
const REST: u32 = 16;
/// The power under which a stretch is quiet: -55 dBFS, the lowest automatic
/// threshold.
const QUIET_POWER: f32 = 3.162_277_7e-6;
/// Samples of one stretch: 8 ms.
const STRETCH: usize = 384;

/// The two models over one capture stream.
pub struct Speech {
    /// `None` if they cannot be read, which a test rules out.
    models: Option<Models>,
    heard: Vec<f32>,
}

/// What a model answers to; the tests of the rules around it script it.
trait Model {
    /// The probability that `frame` holds a voice.
    fn score(&mut self, frame: &[f32; SAMPLES]) -> f32;
    /// Goes back to the rest state.
    fn reset(&mut self);
}

struct Models<M = Silero> {
    first: M,
    second: M,
    filter: Downsampler,
    /// How long it has been quiet, up to [`REST`].
    quiet: u32,
    /// The last frame of that quiet.
    before: [f32; SAMPLES],
}

impl Speech {
    /// Reads the models, which takes some milliseconds.
    #[must_use]
    pub fn new() -> Self {
        Self {
            models: Models::new(),
            heard: Vec::with_capacity(CAPTURED + FRAME),
        }
    }

    /// Takes one frame as the microphone picked it up, at `gain`. Every 32 ms
    /// it returns whether they held a voice. `threshold` is the gate's level
    /// (RMS, 0 to 1), and `soft` lets more soft words through. Without models
    /// everything is a voice, so that the level alone opens the gate.
    pub fn hear(
        &mut self,
        frame: &[i16; FRAME],
        gain: f32,
        threshold: f32,
        soft: bool,
    ) -> Option<bool> {
        let samples = frame.iter().map(|s| f32::from(*s) / 32768.0 * gain);
        self.heard.extend(samples);
        let captured = self.heard.first_chunk::<CAPTURED>()?;
        let voice = match &mut self.models {
            Some(models) => models.voice(captured, threshold, soft),
            None => true,
        };
        self.heard.drain(..CAPTURED);
        Some(voice)
    }
}

impl Default for Speech {
    fn default() -> Self {
        Self::new()
    }
}

impl Models {
    fn new() -> Option<Self> {
        let first = Silero::first()?;
        let second = Silero::second(&first)?;
        Some(Self::with(first, second))
    }
}

impl<M: Model> Models<M> {
    fn with(first: M, second: M) -> Self {
        Self {
            first,
            second,
            filter: Downsampler::new(),
            quiet: 0,
            before: [0.0; SAMPLES],
        }
    }

    fn voice(&mut self, captured: &[f32; CAPTURED], threshold: f32, soft: bool) -> bool {
        let frame = self.filter.pass(captured);
        let first = self.first.score(&frame) >= FIRST_BAR;
        // Both run on every frame: each has a memory to keep.
        let bar = if soft { SECOND_BAR } else { STRICT_SECOND_BAR };
        let second = self.rested(&frame, is_quiet(captured, threshold)) >= bar;
        first || second
    }

    /// The score of the second model, which rests in a silence and wakes with
    /// the last frame of it.
    fn rested(&mut self, frame: &[f32; SAMPLES], quiet: bool) -> f32 {
        if quiet {
            self.quiet = REST.min(self.quiet + 1);
            if self.quiet == REST {
                self.before = *frame;
                return 0.0;
            }
        } else {
            if self.quiet == REST {
                self.second.reset();
                self.second.score(&self.before);
            }
            self.quiet = 0;
        }
        self.second.score(frame)
    }
}

/// Every stretch is under the gate's level and under [`QUIET_POWER`].
fn is_quiet(captured: &[f32; CAPTURED], threshold: f32) -> bool {
    #[expect(clippy::cast_precision_loss, reason = "384 is exact")]
    let most = QUIET_POWER.min(threshold * threshold) * STRETCH as f32;
    let (stretches, _) = captured.as_chunks::<STRETCH>();
    stretches
        .iter()
        .all(|s| s.iter().map(|v| v * v).sum::<f32>() < most)
}

/// Samples each sample of the lower rate is made of.
const TAPS: usize = 31;

/// From 48 to 16 kHz, behind a low-pass filter.
struct Downsampler {
    taps: [f32; TAPS],
    /// The end of the last frame, then this one.
    heard: [f32; CAPTURED + TAPS - 1],
}

impl Downsampler {
    fn new() -> Self {
        use std::f32::consts::PI;
        const CUTOFF: f32 = 0.15;
        #[expect(clippy::cast_precision_loss, reason = "at most 31")]
        let taps: [f32; TAPS] = std::array::from_fn(|i| {
            let n = i as f32 - (TAPS / 2) as f32;
            let sinc = if i == TAPS / 2 {
                2.0 * CUTOFF
            } else {
                (2.0 * PI * CUTOFF * n).sin() / (PI * n)
            };
            sinc * 0.46_f32.mul_add(-(2.0 * PI * i as f32 / (TAPS - 1) as f32).cos(), 0.54)
        });
        let sum: f32 = taps.iter().sum();
        Self {
            taps: taps.map(|tap| tap / sum),
            heard: [0.0; CAPTURED + TAPS - 1],
        }
    }

    fn pass(&mut self, captured: &[f32; CAPTURED]) -> [f32; SAMPLES] {
        self.heard[TAPS - 1..].copy_from_slice(captured);
        let mut frame = [0.0; SAMPLES];
        for (out, near) in frame.iter_mut().zip(self.heard.windows(TAPS).step_by(3)) {
            *out = near.iter().zip(&self.taps).map(|(s, tap)| s * tap).sum();
        }
        self.heard.copy_within(CAPTURED.., 0);
        frame
    }
}

#[cfg(test)]
mod tests {
    use owncord_testutil::recording;

    use super::*;

    fn at(level: f32) -> [f32; CAPTURED] {
        std::array::from_fn(|i| if i % 2 == 0 { level } else { -level })
    }

    #[test]
    fn a_silence_is_under_the_gates_level_and_under_the_lowest_one() {
        assert!(is_quiet(&at(0.001), 0.1));
        assert!(!is_quiet(&at(0.002), 0.1), "over -55 dBFS");
        assert!(!is_quiet(&at(0.001), 0.0005), "over the gate's level");
        let mut click = at(0.0);
        click[CAPTURED - 1] = 0.5;
        assert!(!is_quiet(&click, 0.1), "the last stretch counts too");
    }

    /// Edge case: after half a second of silence the second model starts from
    /// its rest state, whatever it heard before.
    #[test]
    fn the_second_model_forgets_what_was_before_a_silence() {
        let speech = recording("speech");
        let (frames, _) = speech.as_chunks::<CAPTURED>();
        let after = |before: &[[f32; CAPTURED]]| {
            let mut models = Models::new().unwrap();
            for frame in before.iter().chain(&[[0.0; CAPTURED]; 20]) {
                models.voice(frame, 0.01, true);
            }
            models.voice(&frames[2], 0.01, true);
            models.second.score(&[0.0; SAMPLES])
        };
        assert_eq!(after(&[]).to_bits(), after(frames).to_bits());
    }

    /// Answers what it is told to, and keeps what it was asked.
    #[derive(Default)]
    struct Scripted {
        score: f32,
        /// The loudest sample of each frame, `None` for a reset.
        asked: Vec<Option<f32>>,
    }

    impl Model for Scripted {
        fn score(&mut self, frame: &[f32; SAMPLES]) -> f32 {
            let loudest = frame.iter().fold(0.0, |a: f32, b| a.max(b.abs()));
            self.asked.push(Some(loudest));
            self.score
        }

        fn reset(&mut self) {
            self.asked.push(None);
        }
    }

    /// A sound that the filter leaves as it is, at `level`.
    const fn hum(level: f32) -> [f32; CAPTURED] {
        [level; CAPTURED]
    }

    #[test]
    fn each_model_has_its_own_bar() {
        let mut models = Models::with(Scripted::default(), Scripted::default());
        // A voice while more soft words get through, and while they do not.
        for (first, second, soft, strict) in [
            (0.34, 0.89, false, false),
            (0.35, 0.0, true, true),
            (0.0, 0.9, true, false),
            (0.0, 0.94, true, false),
            (0.0, 0.95, true, true),
        ] {
            (models.first.score, models.second.score) = (first, second);
            let voice = [true, false].map(|soft| models.voice(&hum(0.1), 0.01, soft));
            assert_eq!(voice, [soft, strict], "{first} {second}");
        }
    }

    /// The first model hears every frame. The second one rests from the 16th
    /// quiet frame on, and wakes with the last quiet one before the sound.
    #[test]
    fn the_second_model_rests_in_a_silence() {
        let mut models = Models::with(Scripted::default(), Scripted::default());
        for _ in 0..15 {
            models.voice(&hum(0.0001), 0.01, true);
        }
        assert_eq!(models.second.asked.len(), 15);
        models.voice(&hum(0.0001), 0.01, true);
        for _ in 0..3 {
            models.voice(&hum(0.0005), 0.01, true);
        }
        assert_eq!(models.second.asked.len(), 15, "it rests");
        models.second.asked.clear();
        models.voice(&hum(0.1), 0.01, true);
        let asked: Vec<_> = models
            .second
            .asked
            .iter()
            .map(|a| a.map(|a| a > 0.01))
            .collect();
        assert_eq!(asked, [None, Some(false), Some(true)]);
        let last_quiet = models.second.asked[1].unwrap();
        assert!((last_quiet - 0.0005).abs() < 1e-5, "{last_quiet}");
        assert_eq!(models.first.asked.len(), 20);
        // A short pause is no rest.
        models.second.asked.clear();
        for level in [0.0001, 0.0001, 0.1] {
            models.voice(&hum(level), 0.01, true);
        }
        assert_eq!(models.second.asked.iter().flatten().count(), 3);
        assert_eq!(models.second.asked.len(), 3);
    }

    #[test]
    fn a_verdict_comes_every_32_ms() {
        let mut speech = Speech::new();
        let frames: Vec<bool> = (0..16)
            .map(|_| speech.hear(&[0; FRAME], 1.0, 0.01, true).is_some())
            .collect();
        let at: Vec<usize> = (1..=16).filter(|n| frames[n - 1]).collect();
        assert_eq!(at, [4, 7, 10, 13, 16]);
    }
}
