//! What one capture stream runs its frames through: libwebrtc's module,
//! the input volume, RNNoise and the voice gate with automatic sensitivity.

use livekit::webrtc::native::apm::AudioProcessingModule;
use nnnoiseless::DenoiseState;
use owncord_voice_api::{AudioProcessing, Sensitivity};

use super::frames::{FRAME, clamp_i16};
use super::gate::{VoiceGate, slider_db};
use super::lookahead::{LOOKAHEAD, Lookahead};
use super::noise_floor::NoiseFloor;

/// Frames whose loudest level makes one report to the noise-floor estimate.
const REPORT_FRAMES: u32 = 5;

/// Frames after RNNoise starts whose verdict is not trusted: its state
/// settles in its first 100 ms and reads as a voice.
const DENOISE_WARMUP: u32 = 15;

/// The parts of the settings libwebrtc's module is built from.
pub(super) fn module_parts(s: &AudioProcessing) -> (bool, bool, bool) {
    (s.echo_cancellation, s.auto_gain, s.noise_suppression)
}

pub(super) fn module(s: &AudioProcessing) -> AudioProcessingModule {
    let (echo, gain, noise) = module_parts(s);
    AudioProcessingModule::new(echo, gain, true, noise)
}

pub(super) fn volume(s: &AudioProcessing) -> f32 {
    f32::from(s.input_volume.percent()) / 100.0
}

/// Scales `frame` by a gain that moves from `from` to `to` across it, so a
/// slider move does not click.
pub(super) fn apply_gain(frame: &mut [i16; FRAME], from: f32, to: f32) {
    #[expect(clippy::float_cmp, reason = "exact unity: set, never computed")]
    if from == 1.0 && to == 1.0 {
        return;
    }
    #[expect(clippy::cast_precision_loss, reason = "480 is exact")]
    let step = (to - from) / FRAME as f32;
    let mut gain = from;
    for s in frame {
        gain += step;
        *s = clamp_i16(f32::from(*s) * gain);
    }
}

/// A frame's level: RMS, 0 to 1.
pub(super) fn rms(frame: &[i16; FRAME]) -> f32 {
    let power: f32 = frame
        .iter()
        .map(|s| {
            let v = f32::from(*s) / 32768.0;
            v * v
        })
        .sum();
    #[expect(clippy::cast_precision_loss, reason = "480 is exact")]
    let mean = power / FRAME as f32;
    mean.sqrt()
}

/// RNNoise over one capture stream.
pub(super) struct Denoiser {
    state: Box<DenoiseState<'static>>,
    frames: u32,
    input: [f32; FRAME],
    output: [f32; FRAME],
}

// RNNoise and libwebrtc work in the same 10 ms frames.
const _: () = assert!(DenoiseState::FRAME_SIZE == FRAME);

impl Denoiser {
    pub(super) fn new() -> Self {
        Self {
            state: DenoiseState::new(),
            frames: 0,
            input: [0.0; FRAME],
            output: [0.0; FRAME],
        }
    }

    /// Runs over `frame`; writes the result back only when `apply` is set.
    /// Returns the probability that the frame is a voice (0 while warming
    /// up).
    pub(super) fn process(&mut self, frame: &mut [i16; FRAME], apply: bool) -> f32 {
        // RNNoise takes floats in the 16-bit range.
        for (i, s) in self.input.iter_mut().zip(frame.iter()) {
            *i = f32::from(*s);
        }
        let probability = self.state.process_frame(&mut self.output, &self.input);
        if apply {
            for (s, o) in frame.iter_mut().zip(&self.output) {
                *s = clamp_i16(*o);
            }
        }
        self.frames = self.frames.saturating_add(1);
        if self.frames > DENOISE_WARMUP {
            probability
        } else {
            0.0
        }
    }
}

/// Automatic sensitivity over the frames of one capture stream.
pub(super) struct Auto {
    pub(super) floor: NoiseFloor,
    /// Frames since the last report, and the loudest among them.
    frames: u32,
    peak: f32,
}

impl Auto {
    pub(super) fn new(seed: Option<f32>) -> Self {
        Self {
            floor: NoiseFloor::new(seed),
            frames: 0,
            peak: 0.0,
        }
    }

    /// Takes one frame's level; returns a threshold (dBFS) that moved.
    pub(super) fn hear(&mut self, rms: f32, now: u64) -> Option<f32> {
        self.peak = self.peak.max(rms);
        self.frames += 1;
        if self.frames < REPORT_FRAMES {
            return None;
        }
        self.frames = 0;
        self.floor.push(std::mem::take(&mut self.peak), now)
    }
}

/// The enhanced suppression runs: it works on top of the normal one.
pub(super) fn enhances(s: &AudioProcessing) -> bool {
    s.noise_suppression && s.enhanced_suppression
}

/// Frames the voice runs behind the gate: the user's own number with the
/// enhanced suppression.
pub(super) fn buffer(s: &AudioProcessing) -> usize {
    if enhances(s) {
        usize::from(s.voice_buffer_ms.div_ceil(10))
    } else {
        LOOKAHEAD
    }
}

/// The voice gate with what runs around it.
pub(super) struct Gated {
    pub(super) gate: VoiceGate,
    /// Where it opens (dBFS).
    pub(super) threshold_db: f32,
    /// Moves the threshold; `None` on a fixed one.
    pub(super) auto: Option<Auto>,
    /// The voice behind the gate's detector.
    pub(super) late: Lookahead,
}

impl Gated {
    /// The gate `settings` ask for (`None`: everything is sent). It starts
    /// open; automatic sensitivity starts from what was `learned`.
    pub(super) fn new(settings: &AudioProcessing, learned: Option<f32>) -> Option<Self> {
        let sensitivity = settings.sensitivity;
        let auto = (sensitivity == Sensitivity::Auto).then(|| Auto::new(learned));
        let db = match (&auto, sensitivity) {
            (Some(auto), _) => auto.floor.threshold_db(),
            (None, Sensitivity::Manual(at)) => slider_db(at)?,
            (None, Sensitivity::Auto) => return None,
        };
        Some(Self {
            gate: VoiceGate::new(db),
            threshold_db: db,
            auto,
            late: Lookahead::new(buffer(settings)),
        })
    }

    /// Closed until it hears speech: what follows push-to-talk, where the
    /// microphone was closed too.
    pub(super) fn closed(mut self) -> Self {
        self.gate.close();
        self
    }
}
