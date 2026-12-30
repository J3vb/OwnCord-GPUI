//! The clock that moving emoji, profile pictures and the GIFs and stickers of
//! a picker share. Their frames change on common beats, so the views that show
//! them draw once a beat, however many of them are on screen and whatever
//! their own times are.

use std::time::{Duration, Instant};

use gpui::{App, Global};

/// Between two beats. The times most animations use, 50 and 100 ms, fit it.
const BEAT: Duration = Duration::from_millis(50);

/// The first beat of all.
#[derive(Default)]
struct First(Option<Instant>);

impl Global for First {}

/// Where one picture is in its animation.
pub struct Pace {
    first: Instant,
    /// When the frame taken last is over.
    over: Instant,
    /// The beat at which the next frame is due.
    due: Instant,
}

impl Pace {
    /// A picture that starts to play now.
    pub fn start(cx: &mut App) -> Self {
        let now = cx.background_executor().now();
        let first = *cx.default_global::<First>().0.get_or_insert(now);
        Self {
            first,
            over: now,
            due: now,
        }
    }

    /// Takes the next frame, which lasts `shown`: how long it stays from
    /// `now` on, until a beat. `None` for one that is over before it is due.
    pub fn next(&mut self, shown: Duration, now: Instant) -> Option<Duration> {
        // Late by more than a beat (slow to decode, or not drawn for a
        // while): it goes on from here and skips nothing to catch up.
        if now > self.due + BEAT {
            (self.over, self.due) = (now, now);
        }
        self.over += shown;
        if self.over <= self.due {
            return None;
        }
        let into = self.over.saturating_duration_since(self.first).as_nanos() % BEAT.as_nanos();
        let into = Duration::from_nanos(u64::try_from(into).unwrap_or_default());
        self.due = if into.is_zero() {
            self.over
        } else {
            self.over + (BEAT - into)
        };
        Some(self.due.saturating_duration_since(now))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Plays frames of `each` from `from` on for ten seconds: when a new one
    /// came on show, and how many were taken, both since `first`.
    fn plays(first: Instant, from: Duration, each: Duration) -> (Vec<Duration>, u32) {
        let mut now = first + from;
        let mut pace = Pace {
            first,
            over: now,
            due: now,
        };
        let (mut shown, mut taken) = (Vec::new(), 0);
        while now < first + from + ms(10_000) {
            taken += 1;
            if let Some(stays) = pace.next(each, now) {
                shown.push(now - first);
                now += stays;
            }
        }
        (shown, taken)
    }

    /// Pictures with times of their own that started at different moments
    /// draw together, at most twenty times a second, each at its own speed.
    #[test]
    fn pictures_with_other_times_draw_on_the_same_beats() {
        let first = Instant::now();
        let mut draws = BTreeSet::new();
        for (from, each) in [(0, 20), (13, 30), (27, 50), (31, 70), (44, 100)] {
            let (shown, taken) = plays(first, ms(from), ms(each));
            assert!(shown.iter().skip(1).all(|at| at.as_millis() % 50 == 0));
            let time = u64::from(taken) * each;
            assert!((9_950..=10_150).contains(&time), "{each}: {time}");
            draws.extend(shown.iter().skip(1).copied());
        }
        assert!(draws.len() <= 201, "{}", draws.len());
    }

    /// Edge case: the decoder is slower than the animation, or the picture
    /// was off screen for a moment. The next frame shows at once and the
    /// times go on from there; none is skipped to catch up.
    #[test]
    fn a_late_frame_shows_and_the_next_ones_wait_for_it() {
        let first = Instant::now();
        let mut pace = Pace {
            first,
            over: first,
            due: first,
        };
        assert_eq!(pace.next(ms(40), first), Some(ms(50)));
        let late = first + ms(420);
        assert_eq!(pace.next(ms(40), late), Some(ms(80)));
        assert_eq!(pace.next(ms(100), first + ms(500)), Some(ms(100)));
    }
}
