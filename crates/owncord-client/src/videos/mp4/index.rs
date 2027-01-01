//! What the boxes of a file say about its samples: where each is and when it
//! is shown.

use super::fragments::Defaults;
use crate::videos::{REORDER, Unit, nanos};

/// One picture or packet of sound in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Sample {
    pub(super) at: u64,
    pub(super) len: u32,
    /// Decoding can start here.
    pub(super) key: bool,
    /// When it is shown, in the track's own ticks.
    pub(super) time: i64,
}

/// The samples of a track that are known.
#[derive(Debug, Clone, Default)]
pub(super) struct Part {
    pub(super) id: u32,
    /// Ticks a second.
    pub(super) scale: u32,
    pub(super) samples: Vec<Sample>,
    /// How long the last sample lasts.
    pub(super) last: u32,
    /// What the edit list takes off every time.
    pub(super) shift: i64,
    /// Where the next fragment goes on.
    pub(super) next: i64,
}

impl Part {
    /// When a sample is shown, in nanoseconds.
    pub(super) fn nanos(&self, sample: &Sample) -> i64 {
        nanos(sample.time, self.scale)
    }

    /// Whether samples later than `time` (in nanoseconds) are known.
    pub(super) fn reaches(&self, time: i64) -> bool {
        (self.samples.last()).is_some_and(|last| self.nanos(last) > time)
    }

    /// The last sample at or before `time` (in nanoseconds) where decoding
    /// can start; the first one there is when all are later.
    pub(super) fn start(&self, time: i64) -> usize {
        let mut best = None;
        for (ix, sample) in self.samples.iter().enumerate().filter(|(_, s)| s.key) {
            if best.is_some() && self.nanos(sample) > time {
                break;
            }
            best = Some(ix);
        }
        best.unwrap_or(0)
    }

    /// A sample, and what is known of it without its data.
    pub(super) fn unit(&self, ix: usize) -> Option<(Sample, Unit)> {
        let sample = *self.samples.get(ix)?;
        let later = self.samples.iter().skip(ix + 1).take(REORDER);
        let later = later.map(|sample| self.nanos(sample));
        let mut unit = Unit {
            time: self.nanos(&sample),
            settled: later.clone().min().unwrap_or(i64::MAX),
            next: i64::MAX,
            key: sample.key,
            data: Vec::new(),
            trim: (0, 0),
        };
        unit.before(later);
        Some((sample, unit))
    }

    fn length(&self) -> i64 {
        let last = self.samples.iter().map(|s| s.time).max().unwrap_or(0);
        nanos(last.saturating_add(self.last.into()), self.scale)
    }

    fn without_samples(&self) -> Self {
        Self {
            samples: Vec::new(),
            last: 0,
            ..*self
        }
    }
}

/// What is read of a file so far.
#[derive(Debug)]
pub(super) struct Index {
    pub(super) pictures: Part,
    pub(super) sound: Option<Part>,
    pub(super) defaults: Vec<Defaults>,
    /// Where the next box is that may have more samples.
    pub(super) more: Option<u64>,
    /// How many boxes were read, and how many bytes of them may still be.
    pub(super) boxes: usize,
    pub(super) left: u64,
    /// How many of the boxes were fragments.
    pub(super) fragments: usize,
}

impl Index {
    pub(super) fn part(&self, sound: bool) -> Option<&Part> {
        if sound {
            self.sound.as_ref()
        } else {
            Some(&self.pictures)
        }
    }

    /// The track with this id.
    pub(super) fn track(&mut self, id: u32) -> Option<&mut Part> {
        let mut all = std::iter::once(&mut self.pictures).chain(&mut self.sound);
        all.find(|part| part.id == id)
    }

    /// When the last picture or sound that is known ends, in nanoseconds.
    pub(super) fn length(&self) -> i64 {
        let sound = self.sound.as_ref().map_or(0, Part::length);
        self.pictures.length().max(sound)
    }

    pub(super) fn without_samples(&self) -> Self {
        Self {
            pictures: self.pictures.without_samples(),
            sound: self.sound.as_ref().map(Part::without_samples),
            defaults: self.defaults.clone(),
            ..*self
        }
    }
}
