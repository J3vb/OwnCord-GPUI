//! The microphone's processing: libwebrtc's audio processing module (echo
//! cancellation, noise suppression, gain control, high-pass filter), then
//! RNNoise, the input volume and the voice gate.
//!
//! Ported from J3vb/OwnCord `Client/src-tauri/src/native_voice/capture.rs`
//! (`Processor`, `Reference`, `apply_gain`) and
//! `Client/src/features/voice/native/nativeVoiceGate.ts` (AGPL-3.0): the
//! same order and constants. While push-to-talk is in use its key replaces the
//! voice gate, at the same place. RNNoise runs after the echo canceller, which
//! needs the linear echo path RNNoise would break; the volume applies
//! before the gate, so the gate judges what is sent. Unlike the current
//! client, no device callback calls libwebrtc: the output callback writes
//! what it plays onto a ring, and the sender thread feeds it to the echo
//! canceller right before each captured frame (section 3.1).

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use livekit::webrtc::native::apm::AudioProcessingModule;
use nnnoiseless::DenoiseState;
use owncord_voice_api::{AudioProcessing, MicLevel, Sensitivity, TalkGate};
use rtrb::Consumer;

use super::capture::CaptureStage;
use super::frames::{FRAME, Framer, SAMPLE_RATE, clamp_i16};
use super::gate::{VoiceGate, slider_db};
use super::lookahead::Lookahead;
use super::noise_floor::{NoiseFloor, to_db};

/// Milliseconds of one frame.
const FRAME_MS: u64 = 10;
/// Frames whose loudest level makes one report to the noise-floor estimate.
const REPORT_FRAMES: u32 = 5;
/// Frames after RNNoise starts whose verdict is not trusted: its state
/// settles in its first 100 ms and reads as a voice.
const DENOISE_WARMUP: u32 = 15;
/// A level older than this is of a microphone that no longer runs.
const LEVEL_FRESH: Duration = Duration::from_millis(250);
/// [`SAMPLE_RATE`] as libwebrtc takes it.
const RATE: i32 = SAMPLE_RATE.cast_signed();

/// How the microphone is processed, shared by the control side (which
/// writes it) and the sender threads (which follow it). No device callback
/// touches it.
pub(crate) struct Processing {
    settings: Mutex<AudioProcessing>,
    /// Moves with every change, so a sender takes the lock only then.
    generation: AtomicU64,
    /// What the output callback played, mono 48 kHz. One capture stream
    /// runs at a time; its sender thread takes this lock.
    played: Mutex<Consumer<i16>>,
    /// The automatic threshold (dBFS, as bits) the last capture stream
    /// learned; the next one starts from it. NaN before the first.
    learned: AtomicU32,
    /// What the microphone last heard, for [`Self::take_level`]. Written by
    /// the sender thread and read by the UI; no device callback takes it.
    heard: Mutex<Option<Heard>>,
    /// Push-to-talk: [`TALK_OFF`], [`TALK_HELD`], or from [`TALK_UP`] on
    /// the millisecond of `clock` at which the microphone closes. Read for
    /// every frame.
    talk: AtomicU64,
    /// Milliseconds since some moment.
    clock: Clock,
}

type Clock = Box<dyn Fn() -> u64 + Send + Sync>;

/// Push-to-talk is not in use.
const TALK_OFF: u64 = 0;
/// The key is down.
const TALK_HELD: u64 = 1;
/// The key is up; the microphone closed long ago.
const TALK_UP: u64 = 2;

/// The level of the frames since the last reading.
struct Heard {
    level: MicLevel,
    at: Instant,
    /// Read since it was written: the next frame starts a new peak.
    read: bool,
}

impl Processing {
    pub(crate) fn new(played: Consumer<i16>) -> Self {
        let start = Instant::now();
        let clock = move || u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        Self::with_clock(played, Box::new(clock))
    }

    fn with_clock(played: Consumer<i16>, clock: Clock) -> Self {
        Self {
            settings: Mutex::new(AudioProcessing::default()),
            generation: AtomicU64::new(0),
            played: Mutex::new(played),
            learned: AtomicU32::new(f32::NAN.to_bits()),
            heard: Mutex::new(None),
            talk: AtomicU64::new(TALK_OFF),
            clock,
        }
    }

    /// Applies to the next captured frame. The delay of a release runs from
    /// this call, also while no frame arrives. Only a key that was down has
    /// one: push-to-talk switched on closes the microphone at once.
    pub(crate) fn set_talk(&self, gate: TalkGate) {
        let now = (self.clock)();
        let next = |before| match gate {
            TalkGate::Off => TALK_OFF,
            TalkGate::Held => TALK_HELD,
            TalkGate::Released { delay_ms } => match before {
                TALK_HELD => TALK_UP + now + u64::from(delay_ms),
                TALK_OFF => TALK_UP,
                closes => closes,
            },
        };
        self.talk.update(Ordering::AcqRel, Ordering::Acquire, next);
    }

    fn talk(&self) -> u64 {
        self.talk.load(Ordering::Acquire)
    }

    pub(crate) fn set(&self, settings: AudioProcessing) {
        let mut held = self.settings.lock().unwrap_or_else(PoisonError::into_inner);
        if *held != settings {
            *held = settings;
            self.generation.fetch_add(1, Ordering::Release);
        }
    }

    fn get(&self) -> (u64, AudioProcessing) {
        let held = self.settings.lock().unwrap_or_else(PoisonError::into_inner);
        (self.generation.load(Ordering::Acquire), *held)
    }

    /// The settings when they moved past generation `seen`.
    fn changed(&self, seen: u64) -> Option<(u64, AudioProcessing)> {
        (self.generation.load(Ordering::Acquire) != seen).then(|| self.get())
    }

    fn learned(&self) -> Option<f32> {
        let db = f32::from_bits(self.learned.load(Ordering::Relaxed));
        db.is_finite().then_some(db)
    }

    fn learn(&self, db: f32) {
        self.learned.store(db.to_bits(), Ordering::Relaxed);
    }

    /// Takes one frame's level.
    fn hear(&self, level: f32, threshold_db: Option<f32>, open: bool) {
        let at = Instant::now();
        let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        let peak = heard
            .as_ref()
            .filter(|h| !h.read && at.duration_since(h.at) < LEVEL_FRESH)
            .map_or(f32::MIN, |h| h.level.level_db);
        *heard = Some(Heard {
            level: MicLevel {
                level_db: to_db(level).max(peak),
                threshold_db,
                open,
            },
            at,
            read: false,
        });
    }

    /// The loudest level since the last call; `None` when no microphone
    /// runs.
    pub(crate) fn take_level(&self) -> Option<MicLevel> {
        let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        let heard = heard.as_mut().filter(|h| h.at.elapsed() < LEVEL_FRESH)?;
        heard.read = true;
        Some(heard.level)
    }

    /// Hands everything played since the last call to `take`.
    fn drain_played(&self, mut take: impl FnMut(&[i16])) {
        let mut played = self.played.lock().unwrap_or_else(PoisonError::into_inner);
        let queued = played.slots();
        if let Ok(chunk) = played.read_chunk(queued) {
            let (a, b) = chunk.as_slices();
            take(a);
            take(b);
            chunk.commit_all();
        }
    }
}

/// The parts of the settings libwebrtc's module is built from.
fn module_parts(s: &AudioProcessing) -> (bool, bool, bool) {
    (s.echo_cancellation, s.auto_gain, s.noise_suppression)
}

fn module(s: &AudioProcessing) -> AudioProcessingModule {
    let (echo, gain, noise) = module_parts(s);
    AudioProcessingModule::new(echo, gain, true, noise)
}

fn volume(s: &AudioProcessing) -> f32 {
    f32::from(s.input_volume.percent()) / 100.0
}

/// Scales `frame` by a gain that moves from `from` to `to` across it, so a
/// slider move does not click.
fn apply_gain(frame: &mut [i16; FRAME], from: f32, to: f32) {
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
fn rms(frame: &[i16; FRAME]) -> f32 {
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
struct Denoiser {
    state: Box<DenoiseState<'static>>,
    frames: u32,
    input: [f32; FRAME],
    output: [f32; FRAME],
}

// RNNoise and libwebrtc work in the same 10 ms frames.
const _: () = assert!(DenoiseState::FRAME_SIZE == FRAME);

impl Denoiser {
    fn new() -> Self {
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
    fn process(&mut self, frame: &mut [i16; FRAME], apply: bool) -> f32 {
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
struct Auto {
    floor: NoiseFloor,
    /// Frames since the last report, and the loudest among them.
    frames: u32,
    peak: f32,
}

impl Auto {
    fn new(seed: Option<f32>) -> Self {
        Self {
            floor: NoiseFloor::new(seed),
            frames: 0,
            peak: 0.0,
        }
    }

    /// Takes one frame's level; returns a threshold (dBFS) that moved.
    fn hear(&mut self, rms: f32, now: u64) -> Option<f32> {
        self.peak = self.peak.max(rms);
        self.frames += 1;
        if self.frames < REPORT_FRAMES {
            return None;
        }
        self.frames = 0;
        self.floor.push(std::mem::take(&mut self.peak), now)
    }
}

/// The voice gate with what runs around it.
struct Gated {
    gate: VoiceGate,
    /// Where it opens (dBFS).
    threshold_db: f32,
    /// Moves the threshold; `None` on a fixed one.
    auto: Option<Auto>,
    /// The voice behind the gate's detector.
    late: Lookahead,
}

impl Gated {
    /// The gate `sensitivity` asks for (`None`: everything is sent). It
    /// starts open; automatic sensitivity starts from what was `learned`.
    fn new(sensitivity: Sensitivity, learned: Option<f32>) -> Option<Self> {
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
            late: Lookahead::new(),
        })
    }

    /// Closed until it hears speech: what follows push-to-talk, where the
    /// microphone was closed too.
    fn closed(mut self) -> Self {
        self.gate.close();
        self
    }
}

/// Push-to-talk on one capture stream.
struct Talk {
    /// [`Processing::talk`] as the last frame saw it.
    seen: u64,
    /// A release whose delay is over for this stream, however long it runs.
    over: u64,
    /// The gain the last frame ended on: 1 open, 0 closed.
    gain: f32,
}

impl Talk {
    /// A stream that starts while the key is up starts closed.
    fn new(talk: u64) -> Self {
        Self {
            seen: talk,
            over: talk,
            gain: if talk == TALK_OFF { 1.0 } else { 0.0 },
        }
    }

    fn off(&self) -> bool {
        self.seen == TALK_OFF
    }

    /// Lets the next frame through or silences it, and says which.
    fn pass(&mut self, frame: &mut [i16; FRAME], now: u64) -> bool {
        let open = match self.seen {
            TALK_OFF | TALK_HELD => true,
            closes => closes != self.over && now < closes - TALK_UP,
        };
        let target = if open { 1.0 } else { 0.0 };
        apply_gain(frame, self.gain, target);
        self.gain = target;
        open
    }
}

/// The processing of one capture stream, on its sender thread.
pub(crate) struct Processor {
    shared: std::sync::Arc<Processing>,
    /// The generation `settings` came from.
    seen: u64,
    settings: AudioProcessing,
    apm: AudioProcessingModule,
    /// Runs for the enhanced suppression, for the gate's verdict, or both.
    denoise: Option<Denoiser>,
    /// The gain the last frame ended on.
    gain: f32,
    /// `None` while push-to-talk is in use: a quiet word is sent too.
    gated: Option<Gated>,
    talk: Talk,
    /// What was played, in whole frames.
    played: Framer,
    /// Milliseconds of audio processed.
    now: u64,
}

impl Processor {
    pub(crate) fn new(shared: std::sync::Arc<Processing>) -> Self {
        let (seen, settings) = shared.get();
        // What played while no microphone ran is no echo of this one's.
        shared.drain_played(|_| {});
        let talk = Talk::new(shared.talk());
        let gated = talk
            .off()
            .then(|| Gated::new(settings.sensitivity, shared.learned()))
            .flatten();
        Self {
            seen,
            settings,
            apm: module(&settings),
            denoise: None,
            gain: volume(&settings),
            gated,
            talk,
            played: Framer::default(),
            now: 0,
            shared,
        }
    }

    /// Takes a change of the settings, rebuilding only the parts it moves.
    fn follow(&mut self) {
        self.follow_talk();
        let Some((seen, next)) = self.shared.changed(self.seen) else {
            return;
        };
        let old = std::mem::replace(&mut self.settings, next);
        self.seen = seen;
        if module_parts(&old) != module_parts(&next) {
            self.apm = module(&next);
        }
        if old.sensitivity != next.sensitivity && self.talk.off() {
            let late = self.gated.take().map(|g| g.late);
            self.gated = Gated::new(next.sensitivity, self.shared.learned());
            // The voice on its way goes on.
            if let (Some(gated), Some(late)) = (&mut self.gated, late) {
                gated.late = late;
            }
        }
        if old.input_volume != next.input_volume
            && let Some(auto) = self.gated.as_mut().and_then(|g| g.auto.as_mut())
        {
            auto.floor.reset(self.now);
        }
    }

    /// Takes a press, a release, or push-to-talk switched on or off: the
    /// voice gate runs only while it is off.
    fn follow_talk(&mut self) {
        let was_off = self.talk.off();
        self.talk.seen = self.shared.talk();
        let off = self.talk.off();
        if off != was_off {
            self.gated = off
                .then(|| Gated::new(self.settings.sensitivity, self.shared.learned()))
                .flatten()
                .map(Gated::closed);
        }
    }

    /// Feeds what was played since the last frame to the echo canceller.
    fn hear_played(&mut self) {
        let (apm, played, echo) = (
            &mut self.apm,
            &mut self.played,
            self.settings.echo_cancellation,
        );
        self.shared.drain_played(|pcm| {
            if echo {
                played.push(pcm.iter().copied(), |frame| {
                    let mut frame = *frame;
                    // A failed frame only weakens the reference.
                    drop(apm.process_reverse_stream(&mut frame, RATE, 1));
                });
            }
        });
    }
}

impl CaptureStage for Processor {
    fn sending_starts(&mut self) {
        if let Some(gated) = &mut self.gated {
            gated.late.clear();
        }
        // A key that went up while nothing was sent leaves nothing to end.
        let talk = self.shared.talk();
        if talk >= TALK_UP {
            self.talk.over = talk;
            self.talk.gain = 0.0;
        }
    }

    fn process(&mut self, frame: &mut [i16; FRAME]) -> Option<bool> {
        self.follow();
        self.hear_played();
        self.now += FRAME_MS;
        // A frame the module refuses goes on as it was captured.
        drop(self.apm.process_stream(frame, RATE, 1));
        let enhance = self.settings.noise_suppression && self.settings.enhanced_suppression;
        let probability = if enhance || self.gated.is_some() {
            self.denoise
                .get_or_insert_with(Denoiser::new)
                .process(frame, enhance)
        } else {
            self.denoise = None;
            0.0
        };
        let target = volume(&self.settings);
        apply_gain(frame, self.gain, target);
        self.gain = target;
        let level = rms(frame);
        let talks = self.talk.pass(frame, (self.shared.clock)());
        let Some(gated) = self.gated.as_mut() else {
            self.shared.hear(level, None, talks);
            // Closed is a verdict; open, the server hears who speaks.
            return (!talks).then_some(false);
        };
        let open = gated.gate.update(level, probability);
        if let Some(db) = gated.auto.as_mut().and_then(|a| a.hear(level, self.now)) {
            gated.gate.retune(db);
            gated.threshold_db = db;
            self.shared.learn(db);
        }
        self.shared.hear(level, Some(gated.threshold_db), open);
        gated.late.pass(frame, open, gated.gate.quiet());
        Some(gated.gate.speaking())
    }
}

#[cfg(test)]
mod tests {
    use super::super::lookahead::LOOKAHEAD;
    use super::*;
    use owncord_voice_api::PeerVolume;
    use rtrb::{Producer, RingBuffer};
    use std::collections::VecDeque;
    use std::sync::Arc;

    /// Everything off and nothing gated.
    const RAW: AudioProcessing = AudioProcessing {
        echo_cancellation: false,
        noise_suppression: false,
        enhanced_suppression: false,
        auto_gain: false,
        input_volume: PeerVolume::DEFAULT,
        output_volume: PeerVolume::DEFAULT,
        sensitivity: Sensitivity::Manual(100),
    };

    struct Rig {
        shared: Arc<Processing>,
        played: Producer<i16>,
        stage: Processor,
        /// Drives [`Self::noise`].
        seed: u32,
        /// Milliseconds, moved on by every frame.
        clock: Arc<AtomicU64>,
    }

    impl Rig {
        fn new(settings: AudioProcessing) -> Self {
            let (played, consumer) = RingBuffer::new(super::super::frames::PLAYED_RING);
            let clock = Arc::new(AtomicU64::new(0));
            let now = Arc::clone(&clock);
            let now = Box::new(move || now.load(Ordering::SeqCst));
            let shared = Arc::new(Processing::with_clock(consumer, now));
            shared.set(settings);
            Self {
                stage: Processor::new(shared.clone()),
                shared,
                played,
                seed: 1,
                clock,
            }
        }

        /// White noise at `amplitude` (a small xorshift, no dependency).
        fn noise(&mut self, amplitude: f32) -> [i16; FRAME] {
            std::array::from_fn(|_| {
                self.seed ^= self.seed << 13;
                self.seed ^= self.seed >> 17;
                self.seed ^= self.seed << 5;
                let unit = f32::from((self.seed >> 16) as u16) / 32_768.0 - 1.0;
                clamp_i16(unit * amplitude * 32_768.0)
            })
        }

        /// `frames` of noise in; the last verdict and the level of the last
        /// quarter out.
        fn run(&mut self, frames: usize, amplitude: f32) -> (Option<bool>, f32) {
            let (mut verdict, mut level, mut counted) = (None, 0.0, 0.0);
            for n in 0..frames {
                let mut frame = self.noise(amplitude);
                self.clock.fetch_add(FRAME_MS, Ordering::SeqCst);
                verdict = self.stage.process(&mut frame);
                if n >= frames * 3 / 4 {
                    level += rms(&frame);
                    counted += 1.0;
                }
            }
            (verdict, level / counted)
        }
    }

    #[test]
    fn without_processing_the_input_volume_alone_scales_the_microphone() {
        let mut r = Rig::new(RAW);
        let (verdict, unity) = r.run(40, 0.1);
        assert_eq!(verdict, None, "no gate, no ring of our own");
        r.shared.set(AudioProcessing {
            input_volume: PeerVolume::new(200),
            ..RAW
        });
        let (_, double) = r.run(40, 0.1);
        assert!((double / unity - 2.0).abs() < 0.1, "{unity} {double}");
        r.shared.set(AudioProcessing {
            input_volume: PeerVolume::new(0),
            ..RAW
        });
        assert!(r.run(40, 0.1).1 < 1e-6);
    }

    #[test]
    fn a_volume_change_ramps_over_one_frame() {
        let mut frame = [10_000; FRAME];
        apply_gain(&mut frame, 1.0, 0.0);
        assert!(frame.first().is_some_and(|s| *s > 9_900));
        assert!(frame.last().is_some_and(|s| s.abs() < 50));
        let mut frame = [30_000; FRAME];
        apply_gain(&mut frame, 2.0, 2.0);
        assert!(frame.iter().all(|s| *s == i16::MAX));
    }

    /// Steady noise is no voice: each suppression lowers it, and a gate
    /// closes on it and sends digital silence.
    #[test]
    fn steady_noise_is_suppressed_and_does_not_hold_the_gate_open() {
        let raw = Rig::new(RAW).run(300, 0.05).1;
        let standard = AudioProcessing {
            noise_suppression: true,
            ..RAW
        };
        let suppressed = Rig::new(standard).run(300, 0.05).1;
        assert!(suppressed < raw * 0.7, "{suppressed} of {raw}");
        let enhanced = AudioProcessing {
            enhanced_suppression: true,
            ..standard
        };
        let voice_only = Rig::new(enhanced).run(300, 0.05).1;
        assert!(voice_only < suppressed, "{voice_only} of {suppressed}");
        // Without the first switch the second does nothing.
        let alone = AudioProcessing {
            enhanced_suppression: true,
            ..RAW
        };
        let level = Rig::new(alone).run(300, 0.05).1;
        assert!((level / raw - 1.0).abs() < 0.05, "{level} of {raw}");
        for sensitivity in [Sensitivity::Manual(99), Sensitivity::Auto] {
            let mut gated = Rig::new(AudioProcessing { sensitivity, ..RAW });
            let (verdict, level) = gated.run(400, 0.05);
            assert_eq!((verdict, level), (Some(false), 0.0), "{sensitivity:?}");
        }
    }

    /// What the speakers play and the microphone hears a little later is
    /// taken out; without echo cancellation it is sent.
    #[test]
    fn what_was_played_is_taken_out_of_the_microphone() {
        let echo = |on: bool| {
            let mut r = Rig::new(AudioProcessing {
                echo_cancellation: on,
                ..RAW
            });
            // 40 ms between the speaker and the microphone.
            let mut air = VecDeque::from([[0_i16; FRAME]; 4]);
            let (mut level, mut counted) = (0.0, 0.0);
            for n in 0..600 {
                let out = r.noise(0.2);
                let _ = r.played.push_partial_slice(&out);
                air.push_back(out.map(|s| s / 4));
                let mut frame = air.pop_front().unwrap();
                r.stage.process(&mut frame);
                if n >= 400 {
                    level += rms(&frame);
                    counted += 1.0;
                }
            }
            level / counted
        };
        let (with, without) = (echo(true), echo(false));
        assert!(with < without * 0.1, "{with} of {without}");
    }

    /// A capture that reopens (an unmute) starts from the threshold the one
    /// before it learned, and a live change of the sensitivity is followed.
    #[test]
    fn the_learned_threshold_outlives_the_stream_and_changes_apply_live() {
        let mut r = Rig::new(AudioProcessing {
            sensitivity: Sensitivity::Auto,
            ..RAW
        });
        r.run(300, 0.002);
        let learned = r.shared.learned().unwrap();
        assert!(learned < super::super::noise_floor::MAX_DB - 5.0);
        let next = Processor::new(r.shared.clone());
        let auto = next.gated.as_ref().unwrap().auto.as_ref().unwrap();
        assert!((auto.floor.threshold_db() - learned).abs() < 0.01);
        r.shared.set(RAW);
        assert_eq!(r.run(1, 0.05).0, None);
        r.shared.set(AudioProcessing {
            sensitivity: Sensitivity::Manual(50),
            ..RAW
        });
        assert_eq!(r.run(1, 0.05).0, Some(false), "open, but nobody spoke");
        assert!(r.run(40, 0.05).1 > 0.0, "a new gate starts open");
    }

    #[test]
    fn a_reading_holds_the_loudest_level_since_the_last_one() {
        let mut rig = Rig::new(RAW);
        assert_eq!(rig.shared.take_level(), None);
        rig.run(1, 0.5);
        rig.run(1, 0.001);
        let loud = rig.shared.take_level().unwrap();
        assert!(loud.level_db > -20.0 && loud.open, "{loud:?}");
        assert_eq!(loud.threshold_db, None);
        rig.run(1, 0.001);
        let soft = rig.shared.take_level().unwrap();
        assert!(soft.level_db < -55.0, "{soft:?}");
        rig.shared.set(AudioProcessing {
            sensitivity: Sensitivity::Manual(50),
            ..RAW
        });
        // Past the gate's grace and hold: noise under it is not sent.
        rig.run(120, 0.001);
        let gated = rig.shared.take_level().unwrap();
        assert_eq!((gated.threshold_db, gated.open), (Some(-40.0), false));
        if let Some(heard) = rig.shared.heard.lock().unwrap().as_mut() {
            heard.at -= LEVEL_FRESH;
        }
        assert_eq!(rig.shared.take_level(), None, "no microphone runs");
    }

    /// Whether `frames` more frames of noise are sent, frame by frame.
    fn sent(r: &mut Rig, frames: usize) -> Vec<bool> {
        sent_at(r, frames, 0.3)
    }

    fn sent_at(r: &mut Rig, frames: usize, amplitude: f32) -> Vec<bool> {
        (0..frames).map(|_| r.run(1, amplitude).1 > 0.0).collect()
    }

    const UP: TalkGate = TalkGate::Released { delay_ms: 0 };

    #[test]
    fn a_held_key_sends_and_a_release_ends_after_its_delay() {
        let mut r = Rig::new(RAW);
        r.shared.set_talk(UP);
        assert_eq!(sent(&mut r, 3), [true, false, false], "faded out");
        assert_eq!(r.run(1, 0.3).0, Some(false), "our own ring is off");
        let level = r.shared.take_level().unwrap();
        assert!(level.level_db > -20.0 && !level.open, "{level:?}");
        r.shared.set_talk(TalkGate::Held);
        assert_eq!(sent(&mut r, 3), [true; 3]);
        assert_eq!(r.run(1, 0.3).0, None);
        // Two frames within the 25 ms; the next one fades.
        r.shared.set_talk(TalkGate::Released { delay_ms: 25 });
        assert_eq!(sent(&mut r, 5), [true, true, true, false, false]);
        r.shared.set_talk(TalkGate::Off);
        assert_eq!(sent(&mut r, 2), [true; 2]);
    }

    /// Edge case: the device stalls while the key is down, and delivers
    /// again long after the release.
    #[test]
    fn the_delay_of_a_release_runs_while_no_frame_arrives() {
        let mut r = Rig::new(RAW);
        r.shared.set_talk(TalkGate::Held);
        r.run(2, 0.3);
        r.shared.set_talk(TalkGate::Released { delay_ms: 500 });
        r.clock.fetch_add(600, Ordering::SeqCst);
        // Only the fade of the frame that was open before.
        assert_eq!(sent(&mut r, 5), [true, false, false, false, false]);
    }

    /// Edge case: the key goes up while the microphone is muted, and the
    /// unmute comes within the delay.
    #[test]
    fn sending_that_starts_after_a_release_starts_silent() {
        let mut r = Rig::new(RAW);
        r.shared.set_talk(TalkGate::Held);
        r.run(2, 0.3);
        r.shared.set_talk(TalkGate::Released { delay_ms: 2_000 });
        r.stage.sending_starts();
        assert_eq!(sent(&mut r, 5), [false; 5]);
        r.shared.set_talk(TalkGate::Held);
        r.stage.sending_starts();
        assert_eq!(sent(&mut r, 2), [true; 2]);
        // Switched to push-to-talk while muted: the voice gate goes too.
        let mut r = Rig::new(AudioProcessing {
            sensitivity: Sensitivity::Manual(1),
            ..RAW
        });
        r.run(2, 0.3);
        r.shared.set_talk(UP);
        r.stage.sending_starts();
        assert_eq!(sent(&mut r, 2), [false; 2]);
        assert!(r.stage.gated.is_none());
    }

    /// Edge case: the key can no longer be seen, so the sensitivity takes
    /// over. The microphone was closed and stays so until somebody speaks.
    #[test]
    fn the_voice_gate_after_push_to_talk_starts_closed() {
        let mut r = Rig::new(AudioProcessing {
            sensitivity: Sensitivity::Manual(50),
            ..RAW
        });
        for before in [TalkGate::Held, UP] {
            r.shared.set_talk(before);
            r.run(5, 0.001);
            r.shared.set_talk(TalkGate::Off);
            assert_eq!(sent_at(&mut r, 5, 0.001), [false; 5], "{before:?}");
        }
    }

    /// Edge case: the key goes down again while the last release still
    /// waits, and the delay moves while the microphone is closed.
    #[test]
    fn a_press_cancels_a_waiting_close_and_a_new_delay_opens_nothing() {
        let mut r = Rig::new(RAW);
        r.shared.set_talk(TalkGate::Held);
        r.run(2, 0.3);
        r.shared.set_talk(TalkGate::Released { delay_ms: 20 });
        assert_eq!(sent(&mut r, 1), [true]);
        r.shared.set_talk(TalkGate::Held);
        assert_eq!(sent(&mut r, 6), [true; 6]);
        r.shared.set_talk(UP);
        r.run(1, 0.3);
        r.shared.set_talk(TalkGate::Released { delay_ms: 2_000 });
        assert_eq!(sent(&mut r, 3), [false; 3]);
    }

    /// Edge case: a microphone that opens while the key is up (a join, an
    /// unmute) sends nothing, not even its first frame.
    #[test]
    fn a_stream_that_starts_with_the_key_up_starts_silent() {
        let mut r = Rig::new(RAW);
        r.shared.set_talk(TalkGate::Released { delay_ms: 500 });
        r.stage = Processor::new(r.shared.clone());
        assert_eq!(sent(&mut r, 60), [false; 60]);
        r.shared.set_talk(TalkGate::Held);
        r.stage = Processor::new(r.shared.clone());
        assert_eq!(sent(&mut r, 2), [true; 2]);
    }

    #[test]
    fn push_to_talk_replaces_the_voice_gate() {
        let mut r = Rig::new(AudioProcessing {
            sensitivity: Sensitivity::Manual(1),
            ..RAW
        });
        assert_eq!(r.run(300, 0.002).1, 0.0, "the gate holds it back");
        r.shared.set_talk(TalkGate::Held);
        assert!(r.run(200, 0.002).1 > 0.0, "a whisper goes out");
        // A sensitivity picked meanwhile waits for voice activity.
        r.shared.set(AudioProcessing {
            sensitivity: Sensitivity::Manual(2),
            ..RAW
        });
        assert!(r.run(200, 0.002).1 > 0.0);
        r.shared.set_talk(TalkGate::Off);
        assert_eq!(r.run(300, 0.002).1, 0.0);
    }

    /// How many frames after it went in a click comes out.
    #[test]
    fn a_click_comes_out_at_once_after_a_pause() {
        let mut rig = Rig::new(AudioProcessing {
            sensitivity: Sensitivity::Manual(50),
            ..RAW
        });
        // Ten frames after a click, or without one.
        let mut hear = |click: bool| {
            let out: Vec<bool> = (0..10)
                .map(|n| {
                    let mut frame = [if click && n == 0 { 20_000 } else { 0 }; FRAME];
                    rig.stage.process(&mut frame);
                    rms(&frame) > 0.1
                })
                .collect();
            out.iter().position(|out| *out)
        };
        assert_eq!(hear(true), Some(LOOKAHEAD));
        // A new gate counts a pause after its first 500 ms, and closes on one
        // of another 500 ms.
        for _ in 0..6 {
            assert_eq!(hear(false), None);
        }
        assert_eq!(hear(true), Some(0));
    }

    #[test]
    fn a_moved_sensitivity_keeps_the_voice_on_its_way() {
        let at = |v| AudioProcessing {
            sensitivity: Sensitivity::Manual(v),
            ..RAW
        };
        let mut rig = Rig::new(at(50));
        rig.run(LOOKAHEAD, 0.5);
        rig.shared.set(at(60));
        let mut frame = [0; FRAME];
        rig.stage.process(&mut frame);
        assert!(rms(&frame) > 0.1, "the frame from {LOOKAHEAD} frames ago");
        // Sending starts anew: nothing from before goes out.
        rig.run(LOOKAHEAD, 0.5);
        rig.stage.sending_starts();
        rig.stage.process(&mut frame);
        assert_eq!(frame, [0; FRAME]);
    }
}
