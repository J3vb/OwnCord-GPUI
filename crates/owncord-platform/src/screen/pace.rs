//! When a picture is made: at most `fps` times a second while the screen
//! changes, and twice a second while it does not (G-651).

use std::time::{Duration, Instant};

/// The longest time without a picture.
const STILL: Duration = Duration::from_millis(500);

/// What to do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Due {
    /// Wait.
    Nothing,
    /// Make a picture.
    Picture {
        /// The screen did not change since the last one.
        repeat: bool,
        /// As a keyframe.
        key: bool,
    },
    /// One was due, but the encoder is full. The newest comes next time.
    Skipped,
}

/// Decides when the next picture is due.
#[derive(Debug)]
pub(super) struct Pace {
    interval: Duration,
    /// The next picture's turn.
    next: Option<Instant>,
    /// The last picture made.
    made: Option<Instant>,
    /// There is a picture at all, and one not made into video yet.
    any: bool,
    fresh: bool,
    key: bool,
    rest: bool,
}

impl Pace {
    pub(super) fn new(fps: u32) -> Self {
        Self {
            interval: interval(fps),
            next: None,
            made: None,
            any: false,
            fresh: false,
            key: false,
            rest: false,
        }
    }

    pub(super) fn set_fps(&mut self, fps: u32) {
        self.interval = interval(fps);
        self.next = None;
    }

    /// Nobody watches (any more).
    pub(super) fn set_rest(&mut self, rest: bool) {
        self.rest = rest;
    }

    /// The screen changed.
    pub(super) fn fresh(&mut self) {
        self.any = true;
        self.fresh = true;
    }

    /// The next picture is a keyframe, and comes at once.
    pub(super) fn key(&mut self) {
        self.key = true;
    }

    /// When the next picture is due. One up to a quarter early counts, so
    /// that jitter does not halve a screen with the same rate.
    fn at(&self) -> Option<Instant> {
        let still = self.made.map(|made| made + STILL);
        if !self.any {
            None
        } else if self.fresh && !self.rest {
            self.next.map(|next| next - self.interval / 4)
        } else {
            still
        }
    }

    /// What to do at `now`, given whether the encoder has `room`.
    pub(super) fn due(&mut self, now: Instant, room: bool) -> Due {
        let early = self.at().is_some_and(|at| now < at);
        if !self.any || (early && !self.key) {
            return Due::Nothing;
        }
        if !room {
            if early || !self.fresh {
                return Due::Nothing;
            }
            self.advance(now);
            return Due::Skipped;
        }
        self.advance(now);
        self.made = Some(now);
        Due::Picture {
            repeat: !std::mem::take(&mut self.fresh),
            key: std::mem::take(&mut self.key),
        }
    }

    /// The encoder did not take the picture after all: it is due again.
    pub(super) fn again(&mut self, repeat: bool, key: bool) {
        self.fresh |= !repeat;
        self.key |= key;
        self.next = None;
        self.made = None;
    }

    fn advance(&mut self, now: Instant) {
        self.next = Some(match self.next {
            Some(next) if next + self.interval > now => next + self.interval,
            _ => now + self.interval,
        });
    }

    /// How long nothing is due, unless something happens.
    pub(super) fn wait(&self, now: Instant) -> Duration {
        self.at()
            .map_or(STILL, |at| at.saturating_duration_since(now))
            // A picture is due and waits for the encoder, which rings.
            .clamp(Duration::from_millis(1), STILL)
    }
}

fn interval(fps: u32) -> Duration {
    Duration::from_secs(1) / fps.clamp(1, 240)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: Due = Due::Picture {
        repeat: false,
        key: false,
    };
    const SAME: Due = Due::Picture {
        repeat: true,
        key: false,
    };

    /// The pictures made from a screen that changes every `every`
    /// microseconds, over ten seconds.
    fn made(fps: u32, every: u64, jitter: impl Fn(u64) -> u64) -> usize {
        let start = Instant::now();
        let mut pace = Pace::new(fps);
        (0..10_000_000 / every)
            .filter(|n| {
                pace.fresh();
                let at = start + Duration::from_micros(n * every + jitter(*n));
                pace.due(at, true) == NEW
            })
            .count()
    }

    #[test]
    fn a_fast_screen_is_cut_to_the_rate_and_an_equal_one_is_not_halved() {
        assert_eq!(made(60, 16_667, |_| 0), 599);
        // Up to 3 ms late, in no order.
        assert_eq!(made(60, 16_667, |n| n * 7_919 % 3_000), 599);
        let from_240 = made(60, 4_167, |_| 0);
        assert!((598..=602).contains(&from_240), "{from_240}");
        let half = made(30, 16_667, |n| n * 7_919 % 3_000);
        assert!((299..=301).contains(&half), "{half}");
    }

    /// Windows leaves out what comes sooner than half an interval after the
    /// last one it gave (`windows/capture.rs`).
    #[test]
    fn a_screen_of_any_rate_gives_nearly_the_whole_rate() {
        for rate in [60, 75, 90, 100, 120, 144, 165, 240] {
            let start = Instant::now();
            let mut pace = Pace::new(60);
            let (mut gave, mut pictures) = (None, 0);
            for n in 0..rate * 10 {
                let at = start + Duration::from_micros(n * 1_000_000 / rate);
                if gave.is_some_and(|gave| at - gave < pace.interval / 2) {
                    continue;
                }
                gave = Some(at);
                pace.fresh();
                pictures += u32::from(pace.due(at, true) == NEW);
            }
            assert!(
                (595..=602).contains(&pictures),
                "{pictures} of {rate} a second"
            );
        }
    }

    #[test]
    fn a_picture_the_encoder_refused_comes_again_as_it_was() {
        let start = Instant::now();
        let mut pace = Pace::new(60);
        pace.fresh();
        assert_eq!(pace.due(start, true), NEW);
        let still = start + STILL;
        assert_eq!(pace.due(still, true), SAME);
        pace.again(true, false);
        assert_eq!(pace.due(still, true), SAME);
        assert_eq!(pace.due(still, true), Due::Nothing);
    }

    #[test]
    fn a_still_screen_gives_two_a_second_and_a_keyframe_at_once() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut pace = Pace::new(60);
        assert_eq!(pace.due(at(0), true), Due::Nothing, "no picture yet");
        assert_eq!(pace.wait(at(0)), STILL);
        pace.fresh();
        assert_eq!(pace.due(at(0), true), NEW);
        assert_eq!(pace.due(at(499), true), Due::Nothing);
        assert_eq!(pace.wait(at(300)), Duration::from_millis(200));
        assert_eq!(pace.due(at(500), true), SAME);
        pace.key();
        let key = Due::Picture {
            repeat: true,
            key: true,
        };
        assert_eq!(pace.due(at(510), true), key);
        assert_eq!(pace.due(at(520), true), Due::Nothing);
    }

    #[test]
    fn a_change_just_after_a_picture_is_not_lost() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut pace = Pace::new(30);
        pace.fresh();
        assert_eq!(pace.due(at(0), true), NEW);
        // The last change before the screen stands still.
        pace.fresh();
        assert_eq!(pace.due(at(5), true), Due::Nothing);
        let wait = pace.wait(at(5));
        assert!(wait < Duration::from_millis(29), "{wait:?}");
        assert_eq!(pace.due(at(5) + wait, true), NEW);
    }

    #[test]
    fn a_full_encoder_skips_and_keeps_the_newest_and_the_keyframe() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut pace = Pace::new(50);
        pace.fresh();
        pace.key();
        assert_eq!(pace.due(at(0), false), Due::Skipped);
        assert_eq!(pace.due(at(1), false), Due::Nothing, "counted once");
        let key = Due::Picture {
            repeat: false,
            key: true,
        };
        assert_eq!(pace.due(at(2), true), key);
        // Repeats are not counted: nothing is missed.
        assert_eq!(pace.due(at(700), false), Due::Nothing);
        assert_eq!(pace.due(at(710), true), SAME);
    }

    #[test]
    fn without_viewers_a_moving_screen_gives_two_a_second() {
        let start = Instant::now();
        let mut pace = Pace::new(60);
        pace.set_rest(true);
        let count = (0..600_u64)
            .filter(|n| {
                pace.fresh();
                pace.due(start + Duration::from_micros(n * 16_667), true) == NEW
            })
            .count();
        assert!((19..=21).contains(&count), "{count}");
    }
}
