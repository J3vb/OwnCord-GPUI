//! Which picture loads next. One that waits for a slot takes its turn by the
//! draw that last asked for it, so what is on screen goes before what was
//! scrolled past; one that no draw asked for in a while leaves the queue.

use std::cmp::Reverse;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::oneshot;

/// Asks that follow each other faster than this come from one draw,
const ONE_DRAW: Duration = Duration::from_millis(4);

/// but none that comes later than this after the first of the draw: on a fast
/// screen the next draw begins before [`ONE_DRAW`] has passed.
const LONGEST_DRAW: Duration = Duration::from_millis(8);

/// Most pictures that wait for one kind of slot; past it the one that was
/// asked for longest ago leaves.
pub(super) const MOST_WAITING: usize = 256;

/// One time a picture was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Asked {
    draw: u64,
    /// Counts every ask.
    nth: u64,
    at: Instant,
}

/// Numbers the asks and the draws they come from.
#[derive(Default)]
pub(super) struct Asks {
    /// The first ask of the draw under way, and the last one.
    draw: Option<(Instant, Asked)>,
}

impl Asks {
    pub(super) fn next(&mut self) -> Asked {
        self.next_at(Instant::now())
    }

    fn next_at(&mut self, at: Instant) -> Asked {
        let (began, draw, nth) = self.draw.map_or((at, 0, 0), |(began, last)| {
            let nth = last.nth.saturating_add(1);
            if at.saturating_duration_since(last.at) > ONE_DRAW
                || at.saturating_duration_since(began) > LONGEST_DRAW
            {
                (at, last.draw.saturating_add(1), nth)
            } else {
                (began, last.draw, nth)
            }
        });
        let next = Asked { draw, nth, at };
        self.draw = Some((began, next));
        next
    }
}

/// A picture somebody asked for, while it loads.
pub(super) struct Wanted {
    last: Mutex<Asked>,
    /// Whoever wants it asks only once and drops the load when done.
    stays: bool,
}

impl Wanted {
    /// Wanted by a draw, which asks again as long as it shows the picture.
    pub(super) fn by_draw(asked: Asked) -> Arc<Self> {
        Arc::new(Self {
            last: Mutex::new(asked),
            stays: false,
        })
    }

    /// Wanted until its load is dropped, and before all that a draw wants.
    pub(super) fn until_dropped(asked: Asked) -> Arc<Self> {
        Arc::new(Self {
            last: Mutex::new(asked),
            stays: true,
        })
    }

    pub(super) fn again(&self, asked: Asked) {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = asked;
    }

    pub(super) fn last(&self) -> Asked {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Its place in the queue when `last` is its last ask: the largest goes
    /// first, which is the newest draw, from its first ask on.
    fn rank(&self, last: Asked) -> (bool, u64, Reverse<u64>) {
        (self.stays, last.draw, Reverse(last.nth))
    }

    fn given_up(&self, last: Asked, after: Duration) -> bool {
        !self.stays && last.at.elapsed() > after
    }
}

/// Why a picture left the queue without a slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LetGo {
    /// The ask that decided it: whoever asked later is still waiting.
    pub(super) asked: Asked,
    /// No draw asked for it in a while; otherwise the queue was full.
    pub(super) given_up: bool,
}

/// A number of slots and the queue for them. Cheap to clone.
#[derive(Clone)]
pub(super) struct Slots(Arc<Line>);

struct Line {
    given_up_after: Duration,
    queue: Mutex<Queue>,
}

/// Pictures wait only while no slot is free.
struct Queue {
    free: usize,
    waiting: Vec<Waiter>,
}

struct Waiter {
    wanted: Arc<Wanted>,
    turn: oneshot::Sender<Result<Slot, LetGo>>,
}

impl Waiter {
    fn let_go(self, asked: Asked, given_up: bool) {
        drop(self.turn.send(Err(LetGo { asked, given_up })));
    }
}

impl Queue {
    /// Takes out the first of the queue or the last one, with the ask that
    /// puts it there: a draw may ask again at any moment.
    fn pull(&mut self, first: bool) -> Option<(Waiter, Asked)> {
        let asks = self.waiting.iter().map(|w| (w, w.wanted.last()));
        let ranks = asks
            .map(|(w, last)| (w.wanted.rank(last), last))
            .enumerate();
        let (at, (_, last)) = if first {
            ranks.max_by_key(|(_, (rank, _))| *rank)
        } else {
            ranks.min_by_key(|(_, (rank, _))| *rank)
        }?;
        Some((self.waiting.swap_remove(at), last))
    }
}

/// A slot; dropping it hands it to the next in the queue.
pub(super) struct Slot(Slots);

impl Slots {
    /// `free` slots. When one comes free, a picture last asked for longer
    /// than `given_up_after` ago leaves the queue instead of taking it.
    pub(super) fn new(free: usize, given_up_after: Duration) -> Self {
        Self(Arc::new(Line {
            given_up_after,
            queue: Mutex::new(Queue {
                free: free.max(1),
                waiting: Vec::new(),
            }),
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.0.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many stand in the queue.
    #[cfg(test)]
    pub(super) fn waiting(&self) -> usize {
        self.lock().waiting.len()
    }

    /// Waits for a slot. Dropping the future leaves the queue, and passes on
    /// a slot that was given meanwhile.
    pub(super) async fn take(&self, wanted: &Arc<Wanted>) -> Result<Slot, LetGo> {
        let turn = {
            let mut queue = self.lock();
            if let Some(rest) = queue.free.checked_sub(1) {
                queue.free = rest;
                return Ok(Slot(self.clone()));
            }
            let (give, turn) = oneshot::channel();
            queue.waiting.retain(|w| !w.turn.is_closed());
            queue.waiting.push(Waiter {
                wanted: Arc::clone(wanted),
                turn: give,
            });
            if queue.waiting.len() > MOST_WAITING
                && let Some((last, asked)) = queue.pull(false)
            {
                last.let_go(asked, false);
            }
            turn
        };
        // Nobody drops the sender unused; if it were, the picture is asked
        // for again.
        turn.await.unwrap_or_else(|_| {
            Err(LetGo {
                asked: wanted.last(),
                given_up: true,
            })
        })
    }

    /// Gives a slot that came free to the picture asked for last. When that
    /// one was given up, so was every other: all leave and the slot is free.
    fn pass_on(&self) {
        let mut queue = self.lock();
        queue.waiting.retain(|w| !w.turn.is_closed());
        while let Some((next, asked)) = queue.pull(true) {
            if next.wanted.given_up(asked, self.0.given_up_after) {
                next.let_go(asked, true);
                continue;
            }
            drop(queue);
            // A load that ended meanwhile gives the slot back here, and it
            // goes to the one after it.
            drop(next.turn.send(Ok(Slot(self.clone()))));
            return;
        }
        queue.free = queue.free.saturating_add(1);
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.pass_on();
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::task::Poll;

    use super::*;

    const LONG: Duration = Duration::from_secs(60);

    fn asked(draw: u64, nth: u64) -> Asked {
        Asked {
            draw,
            nth,
            at: Instant::now(),
        }
    }

    type Turns = Arc<Mutex<Vec<Result<&'static str, bool>>>>;

    /// Puts `name` in the queue; its turn is noted in `turns` and passed on.
    async fn wait(slots: &Slots, turns: &Turns, name: &'static str, wanted: Arc<Wanted>) {
        let (slots, turns) = (slots.clone(), Arc::clone(turns));
        tokio::spawn(async move {
            let slot = slots.take(&wanted).await;
            let turn = slot.as_ref().map(|_| name).map_err(|l| l.given_up);
            turns.lock().unwrap().push(turn);
        });
        tokio::task::yield_now().await;
    }

    async fn done(slots: &Slots) {
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }
        let queue = slots.lock();
        assert_eq!((queue.free, queue.waiting.len()), (1, 0));
    }

    /// A fling on a fast screen: the pictures come 1 ms apart without a
    /// pause between the draws. The newest still go first, and a full queue
    /// lets go of the oldest.
    #[tokio::test]
    async fn a_fling_without_pauses_is_many_draws() {
        let (mut asks, start) = (Asks::default(), Instant::now());
        let asked: Vec<_> = (0..300)
            .map(|ms| asks.next_at(start + Duration::from_millis(ms)))
            .collect();
        for at_once in asked.chunk_by(|a, b| a.draw == b.draw) {
            assert!(at_once.len() <= 9, "{}", at_once.len());
        }
        let mut queue = Queue {
            free: 0,
            waiting: Vec::new(),
        };
        for a in &asked {
            queue.waiting.push(Waiter {
                wanted: Wanted::by_draw(*a),
                turn: oneshot::channel().0,
            });
        }
        let newest = asked.last().unwrap().draw;
        assert_eq!(queue.pull(true).unwrap().1.draw, newest);
        assert_eq!(queue.pull(false).unwrap().1.draw, 0);
    }

    /// Edge case: a draw asks for a picture again just after it lost its
    /// place. What it was let go for is the older ask, so it is still wanted.
    #[tokio::test]
    async fn an_ask_after_the_place_was_lost_counts() {
        let wanted = Wanted::by_draw(asked(1, 1));
        let (turn, told) = oneshot::channel();
        let waiting = vec![Waiter {
            wanted: Arc::clone(&wanted),
            turn,
        }];
        let mut queue = Queue { free: 0, waiting };
        let (last, at) = queue.pull(false).unwrap();
        wanted.again(asked(2, 2));
        last.let_go(at, false);
        let gone = told.await.unwrap().err().unwrap();
        assert_ne!(gone.asked, wanted.last());
    }

    #[tokio::test]
    async fn the_last_draw_goes_first_and_in_its_own_order() {
        let (slots, turns) = (Slots::new(1, LONG), Turns::default());
        let busy = slots.take(&Wanted::by_draw(asked(0, 0))).await.ok();
        wait(&slots, &turns, "old", Wanted::by_draw(asked(1, 1))).await;
        let again = Wanted::by_draw(asked(1, 2));
        wait(&slots, &turns, "again", Arc::clone(&again)).await;
        wait(&slots, &turns, "new", Wanted::by_draw(asked(2, 3))).await;
        wait(&slots, &turns, "plays", Wanted::until_dropped(asked(0, 0))).await;
        again.again(asked(2, 4));
        drop(busy);
        done(&slots).await;
        let turns = turns.lock().unwrap();
        assert_eq!(*turns, [Ok("plays"), Ok("new"), Ok("again"), Ok("old")]);
    }

    #[tokio::test]
    async fn what_no_draw_asked_for_in_a_while_leaves() {
        let (slots, turns) = (Slots::new(1, Duration::ZERO), Turns::default());
        let busy = slots.take(&Wanted::by_draw(asked(0, 0))).await.ok();
        for nth in 0..3 {
            wait(&slots, &turns, "past", Wanted::by_draw(asked(1, nth))).await;
        }
        drop(busy);
        done(&slots).await;
        assert_eq!(*turns.lock().unwrap(), [Err(true); 3]);

        // One that stays waits on.
        let busy = slots.take(&Wanted::by_draw(asked(0, 0))).await.ok();
        wait(&slots, &turns, "plays", Wanted::until_dropped(asked(0, 0))).await;
        drop(busy);
        done(&slots).await;
        assert_eq!(turns.lock().unwrap().last(), Some(&Ok("plays")));
    }

    #[tokio::test]
    async fn a_full_queue_lets_go_of_the_one_asked_for_longest_ago() {
        let (slots, turns) = (Slots::new(1, LONG), Turns::default());
        let busy = slots.take(&Wanted::by_draw(asked(0, 0))).await.ok();
        wait(&slots, &turns, "first", Wanted::by_draw(asked(0, 1))).await;
        for draw in 1..=MOST_WAITING as u64 {
            wait(&slots, &turns, "later", Wanted::by_draw(asked(draw, draw))).await;
        }
        tokio::task::yield_now().await;
        assert_eq!(*turns.lock().unwrap(), [Err(false)]);
        drop(busy);
        for _ in 0..MOST_WAITING * 4 {
            tokio::task::yield_now().await;
        }
        let turns = turns.lock().unwrap();
        assert_eq!(turns.len(), 1 + MOST_WAITING);
        assert!(turns.iter().skip(1).all(|t| *t == Ok("later")));
    }

    /// Edge cases: a load that ends while it waits, and one that ends when it
    /// was given the slot and had not noticed yet. The next one gets it.
    #[tokio::test]
    async fn a_slot_given_to_a_load_that_ended_is_passed_on() {
        let (slots, turns) = (Slots::new(1, LONG), Turns::default());
        let busy = slots.take(&Wanted::by_draw(asked(0, 0))).await.ok();
        wait(&slots, &turns, "next", Wanted::by_draw(asked(1, 1))).await;
        let ended = Wanted::by_draw(asked(9, 2));
        let given = Wanted::by_draw(asked(8, 3));
        let mut ends = Box::pin(slots.take(&ended));
        let mut gets = Box::pin(slots.take(&given));
        for waits in [&mut ends, &mut gets] {
            let pending = std::future::poll_fn(|cx| Poll::Ready(waits.as_mut().poll(cx)));
            assert!(pending.await.is_pending());
        }
        drop(ends);
        drop(busy);
        assert_eq!(slots.lock().waiting.len(), 1, "only the next one waits");
        drop(gets);
        done(&slots).await;
        assert_eq!(*turns.lock().unwrap(), [Ok("next")]);
    }
}
