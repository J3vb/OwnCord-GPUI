//! The microphone's processing on generated frames.

use super::super::frames::clamp_i16;
use super::super::lookahead::LOOKAHEAD;
use super::super::processing::LEVEL_FRESH;
use super::*;
use owncord_testutil::recording;
use owncord_voice_api::PeerVolume;
use owncord_voice_api::{Sensitivity, TalkGate};
use rtrb::{Producer, RingBuffer};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Everything off and nothing gated.
const RAW: AudioProcessing = AudioProcessing {
    echo_cancellation: false,
    noise_suppression: false,
    enhanced_suppression: false,
    voice_buffer_ms: 100,
    soft_speech: true,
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

    /// A second of somebody who speaks.
    fn speak(&mut self) {
        for mut frame in sound("speech", 1.0) {
            self.clock.fetch_add(FRAME_MS, Ordering::SeqCst);
            self.stage.process(&mut frame);
        }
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

/// A recording at `gain`, in frames.
fn sound(name: &str, gain: f32) -> Vec<[i16; FRAME]> {
    let samples = recording(name);
    let frames = samples.chunks(FRAME);
    let at = |frame: &[f32], i| frame.get(i).map_or(0, |s| clamp_i16(s * gain * 32_768.0));
    frames
        .map(|frame| std::array::from_fn(|i| at(frame, i)))
        .collect()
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

/// What the user can choose for the noise in Voice & video.
fn choices() -> impl Iterator<Item = AudioProcessing> {
    let first = AudioProcessing::default();
    [(false, false), (true, false), (true, true)]
        .into_iter()
        .flat_map(move |(noise_suppression, enhanced_suppression)| {
            [Sensitivity::Auto, Sensitivity::Manual(60)].map(|sensitivity| AudioProcessing {
                noise_suppression,
                enhanced_suppression,
                sensitivity,
                ..first
            })
        })
}

/// The settings of a new install and each of the others: a room with a loud
/// fan is silent for the others, and stays so while somebody types and clicks.
#[test]
fn a_fan_and_a_mouse_are_never_sent() {
    for settings in choices() {
        for fan in [0.003, 0.05] {
            let mut rig = Rig::new(settings);
            let click = sound("mouse-click", 2.5);
            let mut sent = 0;
            for n in 0..800 {
                let mut frame = rig.noise(fan);
                // Two a second, from the third second on.
                if let Some(click) = click.get(n % 50).filter(|_| n >= 200) {
                    for (s, click) in frame.iter_mut().zip(click) {
                        *s = s.saturating_add(*click);
                    }
                }
                rig.stage.process(&mut frame);
                sent += usize::from(rms(&frame) > 0.0);
            }
            assert_eq!(sent, 0, "a fan at {fan} with {settings:?}");
        }
    }
}

/// A voice is sent from its first sound on, soft or loud and wherever it falls
/// in the 32 ms of a verdict. The microphone closes after it although somebody
/// clicks.
#[test]
fn a_voice_is_sent_whole_and_the_clicks_after_it_are_not() {
    let click = sound("mouse-click", 2.5);
    for (n, settings) in choices().enumerate() {
        for gain in [0.3, 1.0, 2.0] {
            let speech = sound("speech", gain);
            for start in [150, 151, 152, 153 + n] {
                let mut rig = Rig::new(settings);
                let mut sent = Vec::new();
                for n in 0..450_usize {
                    let mut frame = rig.noise(0.002);
                    let voice = n.checked_sub(start).and_then(|n| speech.get(n));
                    let clicks = n >= start + speech.len();
                    let key = click.get(n % 25).filter(|_| clicks);
                    for add in voice.into_iter().chain(key) {
                        for (s, add) in frame.iter_mut().zip(add) {
                            *s = s.saturating_add(*add);
                        }
                    }
                    rig.stage.process(&mut frame);
                    sent.push(rms(&frame) > 0.0);
                }
                let what = format!("from {start} at {gain} with {settings:?}");
                // Behind the gate's buffer. The first 30 ms are breath.
                let from = start + LOOKAHEAD;
                let end = from + speech.len();
                assert!(sent[from + 3..end].iter().all(|sent| *sent), "{what}");
                assert!(!sent[..from - 5].contains(&true), "{what}");
                // The hold after the last word, and nothing from then on.
                assert!(!sent[end + 45..].contains(&true), "{what}");
            }
        }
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
    assert_eq!(r.run(1, 0.05).0, Some(false), "nobody spoke");
    assert_eq!(r.run(40, 0.05), (Some(false), 0.0), "a new gate is closed");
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
    // Noise under it is not sent.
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

/// How many frames after it went in a click between words comes out.
#[test]
fn a_click_comes_out_at_once_after_a_pause() {
    let mut rig = Rig::new(AudioProcessing {
        sensitivity: Sensitivity::Manual(50),
        ..RAW
    });
    rig.speak();
    // As many frames as the voice runs behind, and one, with a click or not.
    let mut hear = |click: bool| {
        let out: Vec<bool> = (0..=LOOKAHEAD)
            .map(|n| {
                let loud = if click && n == 0 { 20_000 } else { 0 };
                let mut frame = std::array::from_fn(|i| if i % 20 < 10 { loud } else { -loud });
                rig.stage.process(&mut frame);
                // Louder than any of the words.
                rms(&frame) > 0.4
            })
            .collect();
        out.iter().position(|out| *out)
    };
    assert_eq!(hear(true), Some(LOOKAHEAD));
    // Long enough to catch up, too short to close.
    for _ in 0..2 {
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
    rig.speak();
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

#[test]
fn the_voice_buffer_counts_with_the_enhanced_suppression_only() {
    let at = |enhanced| AudioProcessing {
        noise_suppression: true,
        enhanced_suppression: enhanced,
        voice_buffer_ms: 195,
        ..RAW
    };
    assert_eq!(buffer(&at(true)), 20);
    assert_eq!(buffer(&at(false)), LOOKAHEAD);
    let off = AudioProcessing {
        noise_suppression: false,
        ..at(true)
    };
    assert_eq!(buffer(&off), LOOKAHEAD);
}

#[test]
fn soft_speech_is_kept_back_with_the_enhanced_suppression_only() {
    let at = |noise_suppression, enhanced_suppression, soft_speech| {
        super::soft_speech(&AudioProcessing {
            noise_suppression,
            enhanced_suppression,
            soft_speech,
            ..RAW
        })
    };
    assert!(at(true, true, true));
    assert!(!at(true, true, false));
    assert!(at(true, false, false));
    assert!(at(false, true, false));
}

/// The setting reaches the voice's delay when the processing starts, when it
/// changes, and when the gate is another one.
#[test]
fn the_voice_buffer_is_the_delay_behind_the_gate() {
    let strong = AudioProcessing {
        noise_suppression: true,
        enhanced_suppression: true,
        voice_buffer_ms: 200,
        sensitivity: Sensitivity::Manual(50),
        ..RAW
    };
    let mut rig = Rig::new(strong);
    let mut depth = |settings: Option<AudioProcessing>| {
        if let Some(settings) = settings {
            rig.shared.set(settings);
            rig.run(1, 0.1);
        }
        rig.stage.gated.as_ref().unwrap().late.depth()
    };
    assert_eq!(depth(None), 20);
    let longer = AudioProcessing {
        voice_buffer_ms: 300,
        ..strong
    };
    assert_eq!(depth(Some(longer)), 30);
    let other_gate = AudioProcessing {
        sensitivity: Sensitivity::Auto,
        ..longer
    };
    assert_eq!(depth(Some(other_gate)), 30);
    let normal = AudioProcessing {
        enhanced_suppression: false,
        ..other_gate
    };
    assert_eq!(depth(Some(normal)), LOOKAHEAD);
}

/// The microphone test: the user's own voice from the speakers is not taken
/// out as an echo, and push-to-talk needs no key.
#[test]
fn whoever_hears_themselves_is_heard_without_a_key_or_an_echo_canceller() {
    let mut rig = Rig::new(AudioProcessing {
        echo_cancellation: true,
        ..RAW
    });
    let up = TalkGate::Released { delay_ms: 0 };
    rig.shared.set_talk(up);
    assert_eq!(rig.run(20, 0.2).0, Some(false), "the key is up");
    rig.shared.set_hears_self(true);
    let mut level = 0.0;
    for n in 0..300 {
        // What they say plays at once.
        let mut frame = rig.noise(0.2);
        for s in frame {
            rig.played.push(s).ok();
        }
        assert_eq!(rig.stage.process(&mut frame), None);
        if n >= 200 {
            level += rms(&frame) / 100.0;
        }
    }
    assert!(level > 0.05, "{level}");
    rig.shared.set_hears_self(false);
    assert_eq!(rig.run(20, 0.2).0, Some(false));
}
