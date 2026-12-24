//! Push-to-talk on one capture stream.

use super::denoise::apply_gain;
use super::frames::FRAME;
use super::processing::{TALK_HELD, TALK_OFF, TALK_UP};

/// Push-to-talk on one capture stream.
pub(super) struct Talk {
    /// [`Processing::talk`](super::processing::Processing::talk) as the last
    /// frame saw it.
    pub(super) seen: u64,
    /// A release whose delay is over for this stream, however long it runs.
    pub(super) over: u64,
    /// The gain the last frame ended on: 1 open, 0 closed.
    pub(super) gain: f32,
}

impl Talk {
    /// A stream that starts while the key is up starts closed.
    pub(super) fn new(talk: u64) -> Self {
        Self {
            seen: talk,
            over: talk,
            gain: if talk == TALK_OFF { 1.0 } else { 0.0 },
        }
    }

    pub(super) fn off(&self) -> bool {
        self.seen == TALK_OFF
    }

    /// Lets the next frame through or silences it, and says which.
    pub(super) fn pass(&mut self, frame: &mut [i16; FRAME], now: u64) -> bool {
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
