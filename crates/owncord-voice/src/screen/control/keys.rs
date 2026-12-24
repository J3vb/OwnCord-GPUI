//! When the encoder is asked for a keyframe.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;

/// Between two keyframes.
const KEY_GAP: Duration = Duration::from_millis(500);
/// Between two keyframes after [`KEYS_BEFORE`] within [`KEYS_WITHIN`], so
/// that one bad connection does not cost everybody's picture.
const KEY_GAP_LONG: Duration = Duration::from_secs(2);
const KEYS_BEFORE: usize = 3;
const KEYS_WITHIN: Duration = Duration::from_secs(10);
/// A keyframe that did not come for so long is asked for again.
const KEY_LOST: Duration = Duration::from_secs(1);

/// The keyframes asked for and made.
#[derive(Debug, Default)]
pub(super) struct Keys {
    /// Somebody waits for one.
    pub(super) open: bool,
    /// When the encoder was asked for the one that is under way.
    ordered: Option<Instant>,
    /// When it was asked before, the last [`KEYS_BEFORE`] times.
    before: VecDeque<Instant>,
}

impl Keys {
    pub(super) fn order(&mut self, now: Instant) -> bool {
        let on_its_way = |at: Instant| now.duration_since(at) < KEY_LOST;
        if !self.open || self.ordered.is_some_and(on_its_way) {
            return false;
        }
        let since = |at: &Instant| now.duration_since(*at);
        let many = self.before.len() >= KEYS_BEFORE
            && self
                .before
                .front()
                .is_some_and(|at| since(at) < KEYS_WITHIN);
        let gap = if many { KEY_GAP_LONG } else { KEY_GAP };
        if self.before.back().is_some_and(|at| since(at) < gap) {
            return false;
        }
        self.before.push_back(now);
        if self.before.len() > KEYS_BEFORE {
            self.before.pop_front();
        }
        self.ordered = Some(now);
        true
    }

    /// One went out: whoever asked before now has it.
    pub(super) fn made(&mut self) {
        (self.open, self.ordered) = (false, None);
    }
}
