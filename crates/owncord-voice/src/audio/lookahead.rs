//! The voice runs behind its gate, so that the gate's attack does not cut the
//! start of a word. That delay is only of use while the gate opens: at the
//! first pause after it, the voice catches up, and the next closing brings the
//! delay back. The rules of J3vb/OwnCord `Client/src/lib/voice/micProcessor.ts`
//! (`catchUp`).

use std::collections::VecDeque;

use super::frames::{FRAME, clamp_i16};

/// Frames the voice runs behind the gate.
pub(super) const LOOKAHEAD: usize = 5;
/// A pause this long is skipped in part: the frames it leaves out, and 100 ms
/// for the tail of the last word.
#[expect(clippy::cast_possible_truncation, reason = "5")]
const PAUSE: u32 = LOOKAHEAD as u32 + 10;

/// The voice on its way behind the gate.
pub(super) struct Lookahead {
    late: VecDeque<[i16; FRAME]>,
    /// How many frames it runs behind: [`LOOKAHEAD`], or none once it caught
    /// up.
    behind: usize,
}

impl Lookahead {
    pub(super) fn new() -> Self {
        Self {
            late: VecDeque::with_capacity(LOOKAHEAD + 1),
            behind: LOOKAHEAD,
        }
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
            self.behind = LOOKAHEAD;
        }
        self.late.push_back(*frame);
        let out = (self.late.len() > self.behind)
            .then(|| self.late.pop_front())
            .flatten()
            .filter(|_| open);
        let catches_up = open && quiet >= PAUSE && self.behind > 0;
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
    use super::super::gate::VoiceGate;
    use super::*;

    const VOICE: (f32, f32) = (0.1, 1.0);
    const PAUSED: (f32, f32) = (0.001, 0.0);

    /// A gate that heard speech, with the voice behind it.
    struct Rig {
        gate: VoiceGate,
        lookahead: Lookahead,
        /// The number of the next frame, which is also what is in it.
        next: i16,
    }

    impl Rig {
        fn new() -> Self {
            let mut rig = Self {
                gate: VoiceGate::new(-40.0),
                lookahead: Lookahead::new(),
                next: 1,
            };
            rig.hear(60, VOICE);
            rig
        }

        /// Takes `frames`; how far behind each came out, and `None` for
        /// silence.
        fn hear(&mut self, frames: usize, (level, probability): (f32, f32)) -> Vec<Option<i16>> {
            (0..frames)
                .map(|_| {
                    let mut frame = [self.next; FRAME];
                    let open = self.gate.update(level, probability);
                    self.lookahead.pass(&mut frame, open, self.gate.quiet());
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
        assert_eq!(rig.hear(1, VOICE), [Some(5)]);
        // Shorter than the pause it takes: nothing is left out.
        assert_eq!(rig.hear(14, PAUSED), [Some(5); 14]);
        assert_eq!(rig.hear(3, VOICE), [Some(5); 3]);
        let mut paused = [Some(5); 20];
        paused[14..].fill(Some(0));
        assert_eq!(rig.hear(20, PAUSED), paused);
        assert_eq!(rig.hear(3, VOICE), [Some(0); 3]);
        // Edge case: a word starts right after the gate closed. It opens at
        // the third frame, and the word comes out from its first one on.
        assert_eq!(rig.hear(50, PAUSED).last(), Some(&None));
        let word = [None, None, None, None, Some(5), Some(5), Some(5)];
        assert_eq!(rig.hear(7, VOICE), word);
    }

    /// The jump over the pause does not click.
    #[test]
    fn the_frames_left_out_are_faded_over() {
        let mut lookahead = Lookahead::new();
        for _ in 0..LOOKAHEAD {
            lookahead.pass(&mut [1_000; FRAME], true, 0);
        }
        let mut frame = [-1_000; FRAME];
        lookahead.pass(&mut frame, true, PAUSE);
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
        assert_eq!(rig.hear(7, VOICE), start);
    }
}
