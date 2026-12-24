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
    /// How many samples the call has taken.
    taken: AtomicUsize,
}

impl Default for Beside {
    fn default() -> Self {
        Self {
            samples: [const { AtomicI32::new(0) }; ROOM],
            taken: AtomicUsize::new(0),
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
        let from = self.taken.fetch_add(frames, Ordering::AcqRel);
        let next = move |n| self.at(from.wrapping_add(n));
        (0..frames).map(move |n| next(n).map_or(0.0, |s| level(s.swap(0, Ordering::Relaxed))))
    }

    /// `play`, which also adds what it plays here.
    pub(super) fn noted(self: Arc<Self>, mut play: OutputCallback) -> OutputCallback {
        let taken = self.taken.load(Ordering::Acquire);
        let mut note = Note {
            next: taken,
            seen: taken,
            still: 0,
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
    /// How much the call had taken when it last took something, and how many
    /// samples were played here since.
    seen: usize,
    still: usize,
}

impl Note {
    fn add(&mut self, out: &[f32], channels: usize) {
        let frames = out.chunks_exact(channels.max(1));
        let taken = self.line.taken.load(Ordering::Acquire);
        if taken == self.seen {
            self.still = self.still.saturating_add(frames.len());
        } else {
            (self.seen, self.still) = (taken, 0);
        }
        if self.still > MIX_FRAMES {
            // No call runs.
            self.next = taken;
            return;
        }
        // Behind what the call took, or far ahead after that stood still.
        if self.next.wrapping_sub(taken) > MIX_FRAMES {
            self.next = taken;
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
        // A clip on two channels, then with a chime over it.
        clip(&mut [0.0; FRAME * 2], 2);
        assert_eq!(heard(&m, &mut played), [8_192; FRAME]);
        clip(&mut [0.0; FRAME * 2], 2);
        chime(&mut [0.0; FRAME], 1);
        assert_eq!(heard(&m, &mut played), [24_576; FRAME]);
        assert_eq!(heard(&m, &mut played), [0; FRAME], "once");
    }

    /// Edge case: a clip plays for long before the call starts. The call
    /// hears it from then on, in time, and little of what played before.
    #[test]
    fn a_clip_that_plays_without_a_call_leaves_nothing_behind() {
        let (m, _ctl, mut played) = mixer();
        let line = Arc::<Beside>::default();
        m.hear(Arc::clone(&line));
        let mut clip = Arc::clone(&line).noted(tone(0.25));
        for _ in 0..500 {
            clip(&mut [0.0; FRAME], 1);
        }
        // It stopped before the call.
        for _ in 0..MIX_FRAMES / FRAME {
            assert!(heard(&m, &mut played).iter().all(|s| *s <= 8_192));
        }
        assert_eq!(heard(&m, &mut played), [0; FRAME], "all from before");
        clip(&mut [0.0; FRAME], 1);
        assert_eq!(heard(&m, &mut played), [8_192; FRAME]);
    }
}
