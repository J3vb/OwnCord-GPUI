//! The voice runs behind its gate, so that the gate's attack does not cut the
//! start of a word. That delay is only of use while the gate opens: at the
//! first pause after it, the voice catches up, and the next closing brings the
//! delay back. The rules of J3vb/OwnCord `Client/src/lib/voice/micProcessor.ts`
//! (`catchUp`).

use std::collections::VecDeque;

use super::frames::{FRAME, clamp_i16};

/// Frames the voice runs behind the gate, unless the user set another number:
/// two verdicts of the speech models and what they wait for.
pub(super) const LOOKAHEAD: usize = 10;
/// The most the user can set.
const MOST: usize = 30;
/// A pause is skipped in part once it is longer than the frames that leaves
/// out by this much (100 ms), for the tail of the last word.
const TAIL: usize = 10;

/// The voice on its way behind the gate.
pub(super) struct Lookahead {
    late: VecDeque<[i16; FRAME]>,
    /// How many frames it runs behind the next time the gate opens.
    depth: usize,
    /// How many it runs behind now; none once it caught up.
    behind: usize,
}

impl Lookahead {
    pub(super) fn new(depth: usize) -> Self {
        let depth = depth.min(MOST);
        Self {
            late: VecDeque::with_capacity(MOST + 1),
            depth,
            behind: depth,
        }
    }

    /// Runs `depth` frames behind the gate from its next closing on: a voice
    /// on its way is neither held up nor cut.
    pub(super) fn set_depth(&mut self, depth: usize) {
        self.depth = depth.min(MOST);
    }

    /// The frames the next word runs behind the gate.
    #[cfg(test)]
    pub(super) fn depth(&self) -> usize {
        self.depth
    }

    /// Forgets the voice on its way.
    pub(super) fn clear(&mut self) {
        self.late.clear();
    }

    /// Takes `frame` and puts what goes out now in its place: silence while
    /// the gate is not `open`, or while the delay builds up. `quiet` is for
    /// how many frames an open gate has heard nothing.
    pub(super) fn pass(&mut self, frame: &mut [i16; FRAME], open: bool, quiet: u32) {
        if !open {
            self.behind = self.depth;
            // Nobody hears these: a shorter delay leaves them out.
            let skip = self.late.len().saturating_sub(self.behind);
            self.late.drain(..skip);
        }
        self.late.push_back(*frame);
        let out = (self.late.len() > self.behind)
            .then(|| self.late.pop_front())
            .flatten()
            .filter(|_| open);
        let catches_up = open && self.behind > 0 && pause_covers(self.behind, quiet);
        match out {
            Some(out) if catches_up => {
                // The frames between are left out, all of them quiet.
                fade(frame, &out);
                self.late.clear();
                self.behind = 0;
            }
            out => *frame = out.unwrap_or([0; FRAME]),
        }
    }
}

/// Whether a pause of `quiet` frames is long enough to leave out `behind`.
fn pause_covers(behind: usize, quiet: u32) -> bool {
    usize::try_from(quiet).is_ok_and(|quiet| quiet >= behind + TAIL)
}

/// Fades from `from` to `frame` over the frame.
fn fade(frame: &mut [i16; FRAME], from: &[i16; FRAME]) {
    #[expect(clippy::cast_precision_loss, reason = "480 is exact")]
    let step = 1.0 / FRAME as f32;
    let mut share = 0.0;
    for (to, from) in frame.iter_mut().zip(from) {
        share += step;
        *to = clamp_i16(f32::from(*from).mul_add(1.0 - share, f32::from(*to) * share));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames the voice of these tests runs behind.
    const DEPTH: usize = 5;

    /// What the gate says of a frame.
    #[derive(Clone, Copy, PartialEq)]
    enum Gate {
        Voice,
        Paused,
        Closed,
    }
    use Gate::{Closed, Paused, Voice};

    /// The voice behind a gate that heard speech.
    struct Rig {
        lookahead: Lookahead,
        /// For how many frames the gate has said [`Paused`].
        quiet: u32,
        /// The number of the next frame, which is also what is in it.
        next: i16,
    }

    impl Rig {
        fn new() -> Self {
            let mut rig = Self {
                lookahead: Lookahead::new(DEPTH),
                quiet: 0,
                next: 1,
            };
            rig.hear(60, Voice);
            rig
        }

        /// Takes `frames`; how far behind each came out, and `None` for
        /// silence.
        fn hear(&mut self, frames: usize, gate: Gate) -> Vec<Option<i16>> {
            (0..frames)
                .map(|_| {
                    let mut frame = [self.next; FRAME];
                    self.quiet = if gate == Paused { self.quiet + 1 } else { 0 };
                    self.lookahead.pass(&mut frame, gate != Closed, self.quiet);
                    self.next += 1;
                    let last = frame.last().copied().unwrap_or_default();
                    (last != 0).then(|| self.next - 1 - last)
                })
                .collect()
        }
    }

    #[test]
    fn a_pause_takes_the_delay_away_and_a_closed_gate_brings_it_back() {
        let mut rig = Rig::new();
        assert_eq!(rig.hear(1, Voice), [Some(5)]);
        // Shorter than the pause it takes: nothing is left out.
        assert_eq!(rig.hear(14, Paused), [Some(5); 14]);
        assert_eq!(rig.hear(3, Voice), [Some(5); 3]);
        let mut paused = [Some(5); 20];
        paused[14..].fill(Some(0));
        assert_eq!(rig.hear(20, Paused), paused);
        assert_eq!(rig.hear(3, Voice), [Some(0); 3]);
        // Edge case: a word starts right after the gate closed. It opens at
        // the third frame, and the word comes out from its first one on.
        rig.hear(40, Paused);
        assert_eq!(rig.hear(3, Closed), [None; 3]);
        let word = [None, None, Some(5), Some(5), Some(5)];
        assert_eq!(rig.hear(5, Voice), word);
    }

    /// The jump over the pause does not click.
    #[test]
    fn the_frames_left_out_are_faded_over() {
        let mut lookahead = Lookahead::new(DEPTH);
        for _ in 0..DEPTH {
            lookahead.pass(&mut [1_000; FRAME], true, 0);
        }
        let mut frame = [-1_000; FRAME];
        lookahead.pass(&mut frame, true, 15);
        let step = frame.windows(2).map(|w| (w[1] - w[0]).abs()).max();
        assert!(frame[0] > 990 && step < Some(6), "{step:?}");
        assert_eq!(frame.last(), Some(&-1_000));
    }

    /// Sending that starts anew sends nothing from before, and the word that
    /// starts then is whole.
    #[test]
    fn what_was_on_its_way_can_be_forgotten() {
        let mut rig = Rig::new();
        rig.lookahead.clear();
        let mut start = [None; 7];
        start[5..].fill(Some(5));
        assert_eq!(rig.hear(7, Voice), start);
    }

    /// Edge case: the buffer changes in the middle of a word. That one goes
    /// on whole, and the next one has the new delay, longer or shorter.
    #[test]
    fn another_depth_counts_from_the_next_word() {
        let mut rig = Rig::new();
        rig.lookahead.set_depth(20);
        assert_eq!(rig.hear(7, Voice), [Some(5); 7]);
        rig.hear(60, Closed);
        assert_eq!(rig.hear(25, Voice).last(), Some(&Some(20)));
        rig.lookahead.set_depth(0);
        assert_eq!(rig.hear(7, Voice), [Some(20); 7]);
        // Longer again after it caught up: nothing is held up either.
        rig.hear(35, Paused);
        assert_eq!(rig.hear(2, Voice), [Some(0); 2]);
        rig.lookahead.set_depth(10);
        assert_eq!(rig.hear(2, Voice), [Some(0); 2]);
        rig.lookahead.set_depth(2);
        rig.hear(60, Closed);
        assert_eq!(rig.hear(7, Voice).last(), Some(&Some(2)));
    }
}
