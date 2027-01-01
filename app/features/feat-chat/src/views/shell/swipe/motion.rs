//! What a sideways swipe moves, how far, and where it ends.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::EntityId;
use owncord_client::types::MessageRow;

/// The least a finger travels before letting go opens or closes a list.
const SWIPE: f32 = 60.;
/// The share of the way past which a slow drag does.
const SHARE: f32 = 0.4;
/// A flick does too: this far, this many moves shortly before the lift, over
/// at least this long and at this speed (pixels a millisecond).
const FLICK: f32 = 30.;
const FLICK_MOVES: usize = 3;
const FLICK_WITHIN: Duration = Duration::from_millis(100);
const FLICK_SPAN: Duration = Duration::from_millis(16);
const FLICK_SPEED: f32 = 0.4;
/// How far a message follows the finger, and from where it is a reply.
const FOLLOWS: f32 = 64.;
pub(super) const REPLIES: f32 = 56.;
/// How long a list or a message takes to where it belongs after the lift.
const SETTLE: Duration = Duration::from_millis(160);

/// Where a list comes in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum Side {
    /// The channels.
    Left,
    /// The members, or the profile beside a direct message.
    Right,
}

/// What the finger moves.
pub(super) enum Held {
    /// A list, between hidden (0) and shown (1) over `way` pixels. `still`
    /// where the user wants no motion: it is there or it is not.
    List {
        side: Side,
        opening: bool,
        way: f32,
        still: bool,
    },
    /// A message, drawn by the view `list`.
    Message {
        row: Arc<MessageRow>,
        list: EntityId,
    },
}

/// What letting go does.
pub(super) enum Lets {
    Show(Side, bool),
    Reply(Arc<MessageRow>),
    Nothing,
}

struct Lift {
    at: Instant,
    from: f32,
    to: f32,
}

pub(super) struct Live {
    pub(super) held: Held,
    /// How far the finger is to the right of where it went down.
    pub(super) dx: f32,
    moves: Vec<(Instant, f32)>,
    lift: Option<Lift>,
}

impl Live {
    pub(super) fn new(held: Held) -> Self {
        Self {
            held,
            dx: 0.,
            moves: Vec::new(),
            lift: None,
        }
    }

    /// How far towards what the swipe is for.
    fn toward(&self, dx: f32) -> f32 {
        match self.held {
            Held::List { side, opening, .. } if (side == Side::Left) == opening => dx,
            _ => -dx,
        }
    }

    pub(super) fn follow(&mut self, dx: f32, now: Instant) {
        self.dx = dx;
        self.moves.push((now, self.toward(dx)));
        self.moves
            .retain(|(at, _)| now.duration_since(*at) <= FLICK_WITHIN);
    }

    /// Where the finger holds it: how much of a list shows, or how far a
    /// message is from its place.
    fn under_finger(&self) -> f32 {
        let far = self.toward(self.dx).max(0.);
        match self.held {
            Held::List { opening, still, .. } if still => f32::from(u8::from(!opening)),
            Held::List { opening, way, .. } => {
                let done = (far / way.max(1.)).min(1.);
                if opening { done } else { 1. - done }
            }
            Held::Message { .. } => -far.min(FOLLOWS),
        }
    }

    /// Where it is drawn, `None` once it is where it belongs.
    pub(super) fn drawn(&self, now: Instant) -> Option<f32> {
        let Some(lift) = &self.lift else {
            return Some(self.under_finger());
        };
        let t = now.duration_since(lift.at).as_secs_f32() / SETTLE.as_secs_f32();
        let left = (1. - t).max(0.).powi(3);
        (t < 1.).then_some(lift.to + (lift.from - lift.to) * left)
    }

    /// Whether the finger is up.
    pub(super) fn settles(&self) -> bool {
        self.lift.is_some()
    }

    fn flicked(&self, now: Instant) -> bool {
        let near = |(at, _): &&(Instant, f32)| now.duration_since(*at) <= FLICK_WITHIN;
        let recent: Vec<_> = self.moves.iter().filter(near).collect();
        let (Some((began, from)), Some((ended, to))) = (recent.first(), recent.last()) else {
            return false;
        };
        let span = ended.duration_since(*began);
        self.toward(self.dx) >= FLICK
            && recent.len() >= FLICK_MOVES
            && span >= FLICK_SPAN
            && (to - from) / (span.as_secs_f32() * 1000.) >= FLICK_SPEED
    }

    /// The finger is up; `gone` when the swipe was interrupted instead.
    pub(super) fn let_go(&mut self, gone: bool, now: Instant) -> Lets {
        let far = self.toward(self.dx);
        let (to, lets) = match &self.held {
            Held::List {
                side,
                opening,
                way,
                still,
            } => {
                let least = if *still {
                    SWIPE
                } else {
                    SWIPE.max(SHARE * way)
                };
                let reached = !gone && (far >= least || (!still && self.flicked(now)));
                let shows = reached == *opening;
                let lets = if reached {
                    Lets::Show(*side, shows)
                } else {
                    Lets::Nothing
                };
                (f32::from(u8::from(shows)), lets)
            }
            Held::Message { row, .. } if !gone && far >= REPLIES => {
                (0., Lets::Reply(Arc::clone(row)))
            }
            Held::Message { .. } => (0., Lets::Nothing),
        };
        self.settle(to, now);
        lets
    }

    pub(super) fn settle(&mut self, to: f32, now: Instant) {
        let from = match self.held {
            Held::List { still: true, .. } => to,
            _ => self.under_finger(),
        };
        self.lift = Some(Lift { at: now, from, to });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAY: f32 = 300.;

    fn list(opening: bool, still: bool) -> Live {
        Live::new(Held::List {
            side: Side::Left,
            opening,
            way: WAY,
            still,
        })
    }

    /// Moves `live` to each of `places`, `step` milliseconds apart, and lifts
    /// the finger `rest` milliseconds after the last. Whether the list shows.
    fn swiped(live: &mut Live, places: &[f32], step: u64, rest: u64) -> (Option<bool>, Instant) {
        let mut now = Instant::now();
        for dx in places {
            now += Duration::from_millis(step);
            live.follow(*dx, now);
        }
        now += Duration::from_millis(rest);
        let shows = match live.let_go(false, now) {
            Lets::Show(_, shows) => Some(shows),
            Lets::Reply(_) | Lets::Nothing => None,
        };
        (shows, now)
    }

    #[test]
    fn a_slow_drag_counts_from_two_fifths_of_the_way() {
        let slow = |opening, far| swiped(&mut list(opening, false), &[far / 2., far], 200, 200).0;
        assert_eq!(slow(true, 119.), None);
        assert_eq!(slow(true, 121.), Some(true));
        assert_eq!(slow(false, -119.), None);
        assert_eq!(slow(false, -121.), Some(false));
        assert_eq!(slow(true, -200.), None, "the wrong way");
    }

    #[test]
    fn a_flick_is_short_and_fast_until_the_lift() {
        let flick = [10., 25., 45., 60.];
        assert_eq!(swiped(&mut list(true, false), &flick, 16, 8).0, Some(true));
        assert_eq!(swiped(&mut list(true, false), &flick, 90, 8).0, None);
        let rested = swiped(&mut list(true, false), &flick, 16, 150).0;
        assert_eq!(rested, None, "it stood still before the lift");
        let back = [40., 70., 60., 45.];
        assert_eq!(swiped(&mut list(true, false), &back, 16, 8).0, None);
    }

    /// Edge case: the user wants no motion. The list is there or it is not.
    #[test]
    fn a_still_list_does_not_follow() {
        let mut live = list(true, true);
        live.follow(59., Instant::now());
        assert_eq!(live.drawn(Instant::now()), Some(0.));
        let (shows, now) = swiped(&mut live, &[30., 61.], 200, 200);
        assert_eq!(shows, Some(true));
        assert_eq!(live.drawn(now), Some(1.));
    }

    #[test]
    fn it_goes_from_under_the_finger_to_its_place() {
        let mut live = list(true, false);
        let (_, now) = swiped(&mut live, &[75., 150.], 200, 200);
        let at = |ms| live.drawn(now + Duration::from_millis(ms));
        assert_eq!(at(0), Some(0.5));
        assert!(at(40) < at(80) && at(80) < Some(1.));
        assert_eq!(at(160), None);
    }

    #[test]
    fn an_interrupted_swipe_goes_back() {
        let mut live = list(false, false);
        let now = Instant::now();
        live.follow(-250., now);
        assert!(matches!(live.let_go(true, now), Lets::Nothing));
        let nearly = live.drawn(now + Duration::from_millis(150)).unwrap();
        assert!(nearly > 0.99, "{nearly}");
    }
}
