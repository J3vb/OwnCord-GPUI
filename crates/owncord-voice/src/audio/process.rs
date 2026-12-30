//! The microphone's processing: libwebrtc's audio processing module (echo
//! cancellation, noise suppression, gain control, high-pass filter), then
//! RNNoise, the input volume and the voice gate.
//!
//! Ported from J3vb/OwnCord `Client/src-tauri/src/native_voice/capture.rs`
//! (`Processor`, `Reference`, `apply_gain`, AGPL-3.0): the same order. While
//! push-to-talk is in use its key replaces the voice gate, at the same place.
//! RNNoise runs after the echo canceller, which needs the linear echo path
//! RNNoise would break; the volume applies before the gate, so the gate judges
//! the level of what is sent. Whether it is a voice is judged on the sound
//! before RNNoise, which takes from soft words too. Unlike the current
//! client, no device callback calls libwebrtc: the output callback writes
//! what it plays onto a ring, and the sender thread feeds it to the echo
//! canceller right before each captured frame (section 3.1).

use livekit::webrtc::native::apm::AudioProcessingModule;
use owncord_voice_api::AudioProcessing;

use super::capture::CaptureStage;
use super::denoise::{
    Denoiser, Gated, apply_gain, buffer, enhances, module, module_parts, rms, soft_speech, volume,
};
use super::frames::{FRAME, Framer, SAMPLE_RATE};
use super::processing::{Processing, TALK_UP};
use super::talk::Talk;

/// Milliseconds of one frame.
const FRAME_MS: u64 = 10;
/// [`SAMPLE_RATE`] as libwebrtc takes it.
const RATE: i32 = SAMPLE_RATE.cast_signed();

/// The processing of one capture stream, on its sender thread.
pub(crate) struct Processor {
    shared: std::sync::Arc<Processing>,
    /// The generation `settings` came from.
    seen: u64,
    settings: AudioProcessing,
    apm: AudioProcessingModule,
    /// Runs for the enhanced suppression.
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
            .then(|| Gated::new(&settings, shared.learned()))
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
            let learned = self.shared.learned();
            self.gated = match self.gated.take() {
                Some(gated) => gated.at(next.sensitivity, learned),
                None => Gated::new(&next, learned),
            };
        }
        if let Some(gated) = &mut self.gated {
            gated.late.set_depth(buffer(&next));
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
                .then(|| Gated::new(&self.settings, self.shared.learned()))
                .flatten();
        }
    }

    /// Feeds what was played since the last frame to the echo canceller.
    fn hear_played(&mut self) {
        let (apm, played, echo) = (
            &mut self.apm,
            &mut self.played,
            // Their own voice is no echo to take out.
            self.settings.echo_cancellation && !self.shared.hears_self(),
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
        let target = volume(&self.settings);
        let voice = self.gated.as_mut().and_then(|gated| {
            let opens_at = gated.gate.opens_at();
            let soft = soft_speech(&self.settings);
            gated.speech.hear(frame, target, opens_at, soft)
        });
        if enhances(&self.settings) {
            self.denoise
                .get_or_insert_with(Denoiser::new)
                .process(frame);
        } else {
            self.denoise = None;
        }
        apply_gain(frame, self.gain, target);
        self.gain = target;
        let level = rms(frame);
        let talks = self.talk.pass(frame, (self.shared.clock)());
        let Some(gated) = self.gated.as_mut() else {
            self.shared.hear(level, None, talks);
            // Closed is a verdict; open, the server hears who speaks.
            return (!talks).then_some(false);
        };
        let open = gated.gate.update(level, voice);
        if let Some(db) = gated.auto.as_mut().and_then(|a| a.hear(level, self.now)) {
            gated.gate.retune(db);
            gated.threshold_db = db;
            self.shared.learn(db);
        }
        self.shared.hear(level, Some(gated.threshold_db), open);
        gated.late.pass(frame, open, gated.gate.quiet());
        Some(open)
    }
}

#[cfg(test)]
mod tests;
