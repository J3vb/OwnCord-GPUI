//! What the app plays beside the call: clips, voice messages and its own
//! sounds, each on a stream of its own (D-156, D-231). A loudspeaker brings
//! them to the microphone like the voices of the call, so the echo canceller
//! has to know them. Their callbacks add what they play to one line, and the
//! call's output callback takes it along to the canceller.
//!
//! Atomics only: a device callback waits for nobody, and any number of
//! streams play at once.

use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};

use super::backend::OutputCallback;
use super::frames::{MIX_FRAMES, to_i16};

/// A stream is one period ahead of the call at most, and adds one more.
const ROOM: usize = MIX_FRAMES * 2;

/// The line of the app's streams.
static APP: LazyLock<Arc<Beside>> = LazyLock::new(Arc::default);

/// Mono 48 kHz samples that are played now or soon, added up.
pub(crate) struct Beside {
    samples: [AtomicI32; ROOM],
    /// How many samples the call has taken, and how many the last time.
    taken: AtomicUsize,
    period: AtomicUsize,
    /// How many samples the streams have played since. No call runs when
    /// that goes on.
    idle: AtomicUsize,
}

impl Default for Beside {
    fn default() -> Self {
        Self {
            samples: [const { AtomicI32::new(0) }; ROOM],
            taken: AtomicUsize::new(0),
            period: AtomicUsize::new(0),
            idle: AtomicUsize::new(ROOM),
        }
    }
}

impl Beside {
    /// What the app plays.
    pub(super) fn app() -> Arc<Self> {
        Arc::clone(&APP)
    }

    fn at(&self, n: usize) -> Option<&AtomicI32> {
        self.samples.get(n % ROOM)
    }

    /// The next of what plays, for a call that plays `frames`.
    pub(super) fn take(&self, frames: usize) -> impl Iterator<Item = f32> {
        self.period.store(frames, Ordering::Relaxed);
        self.idle.store(0, Ordering::Relaxed);
        let from = self.taken.fetch_add(frames, Ordering::AcqRel);
        let next = move |n| self.at(from.wrapping_add(n));
        (0..frames).map(move |n| next(n).map_or(0.0, |s| level(s.swap(0, Ordering::Relaxed))))
    }

    /// `play`, which also adds what it plays here.
    pub(super) fn noted(self: Arc<Self>, mut play: OutputCallback) -> OutputCallback {
        let mut note = Note {
            next: self.taken.load(Ordering::Acquire),
            line: self,
        };
        Box::new(move |out, channels| {
            play(out, channels);
            note.add(out, channels);
        })
    }
}

#[expect(clippy::cast_precision_loss, reason = "a few samples of 16 bits")]
fn level(sum: i32) -> f32 {
    sum as f32 / 32_768.0
}

/// One stream's place in the line.
struct Note {
    line: Arc<Beside>,
    /// Where its next sample goes.
    next: usize,
}

impl Note {
    fn add(&mut self, out: &[f32], channels: usize) {
        let frames = out.chunks_exact(channels.max(1));
        let taken = self.line.taken.load(Ordering::Acquire);
        if self.line.idle.fetch_add(frames.len(), Ordering::Relaxed) >= ROOM {
            // No call runs.
            self.next = taken;
            return;
        }
        // One period ahead at least: the call may take the next one while
        // this writes. Behind that, or far ahead after the call stood still,
        // it starts there again.
        let period = self.line.period.load(Ordering::Relaxed);
        if !(period..=MIX_FRAMES).contains(&self.next.wrapping_sub(taken)) {
            self.next = taken.wrapping_add(period);
        }
        for frame in frames.take(MIX_FRAMES) {
            let mono = match frame {
                [l, r, ..] => f32::midpoint(*l, *r),
                [one] => *one,
                [] => 0.0,
            };
            if let Some(sample) = self.line.at(self.next) {
                sample.fetch_add(i32::from(to_i16(mono)), Ordering::Relaxed);
            }
            self.next = self.next.wrapping_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::frames::FRAME;
    use super::super::mixer::mixer;
    use super::*;

    fn tone(level: f32) -> OutputCallback {
        Box::new(move |out, _| out.fill(level))
    }

    /// A period of a call in which nobody speaks; what the echo canceller
    /// gets of it.
    fn heard(m: &super::super::mixer::SharedMixer, played: &mut rtrb::Consumer<i16>) -> Vec<i16> {
        m.render(&mut [0.0; FRAME * 2], 2);
        std::iter::from_fn(|| played.pop().ok()).collect()
    }

    #[test]
    fn a_clip_beside_a_call_reaches_the_echo_canceller() {
        let (m, _ctl, mut played) = mixer();
        let line = Arc::<Beside>::default();
        m.hear(Arc::clone(&line));
        let mut clip = Arc::clone(&line).noted(tone(0.25));
        let mut chime = Arc::clone(&line).noted(tone(0.5));
        assert_eq!(heard(&m, &mut played), [0; FRAME]);
        // A clip on two channels, then with a chime over it: heard one period
        // later.
        clip(&mut [0.0; FRAME * 2], 2);
        assert_eq!(heard(&m, &mut played), [0; FRAME]);
        clip(&mut [0.0; FRAME * 2], 2);
        chime(&mut [0.0; FRAME], 1);
        assert_eq!(heard(&m, &mut played), [8_192; FRAME]);
        assert_eq!(heard(&m, &mut played), [24_576; FRAME]);
        assert_eq!(heard(&m, &mut played), [0; FRAME], "once");
    }

    /// Edge case: clips and sounds play for long before the call starts. The
    /// call hears them from then on, in time, and nothing of before.
    #[test]
    fn what_plays_without_a_call_leaves_nothing_behind() {
        let (m, _ctl, mut played) = mixer();
        let line = Arc::<Beside>::default();
        m.hear(Arc::clone(&line));
        let mut clip = Arc::clone(&line).noted(tone(0.25));
        for _ in 0..500 {
            clip(&mut [0.0; FRAME], 1);
            Arc::clone(&line).noted(tone(0.5))(&mut [0.0; FRAME], 1);
        }
        assert_eq!(heard(&m, &mut played), [0; FRAME]);
        clip(&mut [0.0; FRAME], 1);
        assert_eq!(heard(&m, &mut played), [0; FRAME]);
        assert_eq!(heard(&m, &mut played), [8_192; FRAME]);

        // The call ends and the sounds go on: the next one hears no sum of
        // them all.
        for _ in 0..50 {
            Arc::clone(&line).noted(tone(0.01))(&mut [0.0; FRAME], 1);
        }
        for _ in 0..ROOM / FRAME {
            assert!(heard(&m, &mut played).iter().all(|s| *s < 8_192));
        }
        assert_eq!(heard(&m, &mut played), [0; FRAME]);
    }

    /// Edge case: the call may take its next period at any moment while a
    /// stream writes, so nothing is written there, however late the stream
    /// comes. What came behind the call would be heard a lap later.
    #[test]
    fn a_stream_stays_out_of_the_period_the_call_takes_next() {
        let line = Arc::<Beside>::default();
        let mut play = Arc::clone(&line).noted(tone(0.5));
        let mut heard = 0;
        // How often the call takes a period before each one of the stream.
        for takes in [1, 1, 0, 2, 1, 3, 0, 0, 1, 2, 1, 1].repeat(20) {
            for _ in 0..takes {
                heard += line.take(FRAME).filter(|s| *s > 0.0).count();
            }
            let next = || -> Vec<i32> {
                let from = line.taken.load(Ordering::Relaxed);
                let slots = (from..from + FRAME).filter_map(|n| line.at(n));
                slots.map(|s| s.load(Ordering::Relaxed)).collect()
            };
            let before = next();
            play(&mut [0.0; FRAME], 1);
            assert_eq!(next(), before);
        }
        assert!(heard > FRAME * 150, "{heard} heard");
    }
}
