//! Adds up the sound of several apps. After J3vb/OwnCord
//! `Client/src-tauri/src/native_voice/playout.rs` (AGPL-3.0).

use std::collections::{BTreeMap, VecDeque};

use super::super::{BLOCK, Block, RATE};

/// 10 ms of samples a channel.
const FRAMES: usize = BLOCK / 2;
/// A queue plays once it holds this much, 30 ms, also after it ran dry.
const PRIME: usize = RATE as usize * 30 / 1000;
/// A queue that holds more than this, 200 ms, is cut back to [`PRIME`].
const MOST: usize = RATE as usize / 5;
/// So is one that has held more than it needs for this long, 2 s.
const TRIM_AFTER: usize = RATE as usize * 2;

/// The sound of one stream: left and right together.
#[derive(Default)]
struct Queue {
    samples: VecDeque<[i16; 2]>,
    playing: bool,
    /// Samples played in a row with too much left over.
    over: usize,
}

impl Queue {
    fn cut(&mut self) {
        let excess = self.samples.len().saturating_sub(PRIME);
        self.samples.drain(..excess);
        self.over = 0;
    }
}

/// The streams by their number at the sound server.
#[derive(Default)]
pub(super) struct Mix {
    queues: BTreeMap<u32, Queue>,
}

impl Mix {
    pub(super) fn add(&mut self, stream: u32) {
        self.queues.insert(stream, Queue::default());
    }

    pub(super) fn remove(&mut self, stream: u32) {
        self.queues.remove(&stream);
    }

    pub(super) fn push(&mut self, stream: u32, samples: impl IntoIterator<Item = [i16; 2]>) {
        let Some(queue) = self.queues.get_mut(&stream) else {
            return;
        };
        queue.samples.extend(samples);
        if queue.samples.len() > MOST {
            queue.cut();
        }
    }

    /// The next 10 ms of all of them; silence for those that have none.
    pub(super) fn next(&mut self) -> Block {
        let mut sum = [0i32; BLOCK];
        for queue in self.queues.values_mut() {
            queue.playing |= queue.samples.len() >= PRIME;
            if !queue.playing {
                continue;
            }
            let ready = queue.samples.len().min(FRAMES);
            let (places, _) = sum.as_chunks_mut::<2>();
            for (place, sample) in places.iter_mut().zip(queue.samples.drain(..ready)) {
                place[0] += i32::from(sample[0]);
                place[1] += i32::from(sample[1]);
            }
            if ready < FRAMES {
                queue.playing = false;
            }
            if queue.samples.len() > PRIME + FRAMES {
                queue.over += FRAMES;
                if queue.over >= TRIM_AFTER {
                    queue.cut();
                }
            } else {
                queue.over = 0;
            }
        }
        sum.map(loudest)
    }
}

#[expect(clippy::cast_possible_truncation, reason = "inside the range of i16")]
fn loudest(sample: i32) -> i16 {
    sample.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound(mix: &mut Mix, stream: u32, level: i16, frames: usize) {
        mix.push(stream, vec![[level, -level]; frames]);
    }

    #[test]
    fn streams_are_added_up_and_never_wrap() {
        let mut mix = Mix::default();
        mix.add(1);
        mix.add(2);
        sound(&mut mix, 1, 100, PRIME);
        // Not enough yet: only the first plays.
        sound(&mut mix, 2, 20, PRIME - 1);
        assert_eq!(mix.next()[..2], [100, -100]);
        sound(&mut mix, 2, 20, 1);
        assert_eq!(mix.next()[..2], [120, -120]);
        mix.remove(2);
        assert_eq!(mix.next()[..2], [100, -100]);
        // Dry: silence, until there is 30 ms again.
        assert_eq!(mix.next(), [0; BLOCK]);
        sound(&mut mix, 1, 100, FRAMES);
        assert_eq!(mix.next(), [0; BLOCK]);
        mix.add(3);
        sound(&mut mix, 1, i16::MAX, PRIME);
        sound(&mut mix, 3, i16::MAX, PRIME);
        mix.next();
        assert_eq!(mix.next()[..2], [i16::MAX, i16::MIN]);
        // One that is not known is ignored.
        sound(&mut mix, 9, 5, PRIME);
    }

    #[test]
    fn a_backlog_is_cut_back() {
        let mut mix = Mix::default();
        mix.add(1);
        sound(&mut mix, 1, 1, MOST + 1);
        assert_eq!(mix.queues[&1].samples.len(), PRIME);
        // A smaller one that stays, after two seconds.
        sound(&mut mix, 1, 1, FRAMES * 4);
        for _ in 0..TRIM_AFTER / FRAMES {
            assert!(mix.queues[&1].samples.len() > PRIME + FRAMES);
            mix.next();
            sound(&mut mix, 1, 1, FRAMES);
        }
        assert_eq!(mix.queues[&1].samples.len(), PRIME + FRAMES);
    }
}
