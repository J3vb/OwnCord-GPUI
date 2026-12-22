//! The event pump (section 3.2): tokio-side producers push into a
//! coalescing accumulator and wake the pump; the foreground loop swaps the
//! accumulator out in O(1) and applies it in turns.
//!
//! A turn applies whole groups only. It stops at a group boundary once
//! 2 ms or 2,000 deltas were spent, so one source event (a `ready` diff)
//! is never half-applied; a single group larger than the budget is applied
//! whole in its own turn. Turns are at least 8 ms apart while a burst
//! lasts.
//!
//! The pump is generic over its source so the bridge depends on no
//! workspace crate; the view model implements [`PumpSource`] for the
//! client's accumulator.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::Notify;

/// Where the pump takes its groups from.
pub trait PumpSource: Send + Sync + 'static {
    /// One source event's deltas, applied together.
    type Group;
    /// Takes every pending group, oldest first, in O(1).
    fn take_all(&self) -> VecDeque<Self::Group>;
    /// How many deltas a group holds (for the per-turn budget).
    fn weight(group: &Self::Group) -> usize;
}

/// A wake flag with an async wait that needs no runtime: producers call
/// [`Wake::wake`] from any thread; the foreground loop awaits
/// [`Wake::wait`] on any executor. No wake-up is lost: `Notify` keeps a
/// permit when nobody waits.
#[derive(Debug, Default)]
pub struct Wake {
    flag: AtomicBool,
    notify: Notify,
}

impl Wake {
    /// A wake flag.
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks work pending. Never blocks; cheap when already marked.
    pub fn wake(&self) {
        if !self.flag.swap(true, Ordering::AcqRel) {
            self.notify.notify_one();
        }
    }

    /// Waits until woken, then clears the flag.
    pub async fn wait(&self) {
        loop {
            if self.flag.swap(false, Ordering::AcqRel) {
                return;
            }
            self.notify.notified().await;
        }
    }
}

/// Per-turn limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PumpBudget {
    /// Time spent applying in one turn (2 ms).
    pub time: Duration,
    /// Deltas applied in one turn (2,000).
    pub deltas: usize,
    /// Least time between two turns (8 ms).
    pub floor: Duration,
}

impl Default for PumpBudget {
    fn default() -> Self {
        Self {
            time: Duration::from_millis(2),
            deltas: 2_000,
            floor: Duration::from_millis(8),
        }
    }
}

/// What a turn did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TurnOutcome {
    /// Groups applied.
    pub groups: usize,
    /// Deltas applied.
    pub deltas: usize,
    /// Groups still pending after the turn.
    pub pending: usize,
}

/// The pump. One per client.
pub struct EventPump<S: PumpSource> {
    source: Arc<S>,
    wake: Arc<Wake>,
    pending: VecDeque<S::Group>,
    budget: PumpBudget,
}

impl<S: PumpSource> std::fmt::Debug for EventPump<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventPump")
            .field("pending", &self.pending.len())
            .field("budget", &self.budget)
            .finish_non_exhaustive()
    }
}

impl<S: PumpSource> EventPump<S> {
    /// A pump over `source`, woken through `wake`.
    pub fn new(source: Arc<S>, wake: Arc<Wake>, budget: PumpBudget) -> Self {
        Self {
            source,
            wake,
            pending: VecDeque::new(),
            budget,
        }
    }

    /// One turn: applies whole groups in order until the budget is spent.
    /// What the producers pushed is taken only once nothing is left over, so
    /// waiting work stays where it still merges.
    pub fn turn(&mut self, mut apply: impl FnMut(S::Group)) -> TurnOutcome {
        if self.pending.is_empty() {
            self.pending = self.source.take_all();
        }
        let start = Instant::now();
        let mut out = TurnOutcome::default();
        while let Some(group) = self.pending.pop_front() {
            out.deltas = out.deltas.saturating_add(S::weight(&group));
            out.groups += 1;
            apply(group);
            if out.deltas >= self.budget.deltas || start.elapsed() >= self.budget.time {
                break;
            }
        }
        out.pending = self.pending.len();
        out
    }

    /// The foreground loop: wait for a wake (unless work is left over),
    /// keep the rate floor, run a turn. `sleep` is the executor's timer
    /// (a GPUI timer in the app). Ends when `apply_turn` returns `false`.
    pub async fn run<F, Fut>(self, apply_turn: impl FnMut(&mut Self) -> bool, sleep: F)
    where
        F: Fn(Duration) -> Fut,
        Fut: Future<Output = ()>,
    {
        self.run_timed(apply_turn, sleep, Instant::now).await;
    }

    /// [`EventPump::run`] with the clock that times a turn; it must be the
    /// clock `sleep` runs on, or the floor is measured on another time line.
    async fn run_timed<F, Fut>(
        mut self,
        mut apply_turn: impl FnMut(&mut Self) -> bool,
        sleep: F,
        now: impl Fn() -> Instant,
    ) where
        F: Fn(Duration) -> Fut,
        Fut: Future<Output = ()>,
    {
        loop {
            if self.pending.is_empty() {
                self.wake.wait().await;
            }
            let started = now();
            if !apply_turn(&mut self) {
                return;
            }
            let spent = now().saturating_duration_since(started);
            if let Some(rest) = self.budget.floor.checked_sub(spent)
                && !rest.is_zero()
            {
                sleep(rest).await;
            }
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Source(Mutex<VecDeque<Vec<u32>>>, Arc<Wake>);

    impl Source {
        fn push(&self, g: Vec<u32>) {
            self.0.lock().unwrap().push_back(g);
            self.1.wake();
        }
    }

    impl PumpSource for Source {
        type Group = Vec<u32>;
        fn take_all(&self) -> VecDeque<Vec<u32>> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
        fn weight(g: &Vec<u32>) -> usize {
            g.len()
        }
    }

    fn pump() -> (Arc<Source>, EventPump<Source>) {
        let wake = Arc::new(Wake::new());
        let src = Arc::new(Source(Mutex::default(), Arc::clone(&wake)));
        let budget = PumpBudget {
            time: Duration::from_secs(60),
            ..PumpBudget::default()
        };
        (Arc::clone(&src), EventPump::new(src, wake, budget))
    }

    #[test]
    fn a_turn_never_splits_a_group() {
        let (src, mut p) = pump();
        src.push((0..1500).collect());
        src.push((0..5000).collect()); // larger than a whole turn
        src.push((0..10).collect());
        let mut seen = Vec::new();
        let t1 = p.turn(|g| seen.push(g.len()));
        // The first group (1,500) is under budget, so the 5,000 group is
        // taken whole, then the turn stops at the boundary.
        assert_eq!(t1.groups, 2);
        assert_eq!(t1.deltas, 6500);
        assert_eq!(t1.pending, 1);
        let t2 = p.turn(|g| seen.push(g.len()));
        assert_eq!((t2.groups, t2.pending), (1, 0));
        assert_eq!(seen, [1500, 5000, 10]);
    }

    #[test]
    fn order_is_kept_across_turns_and_new_pushes() {
        let (src, mut p) = pump();
        for i in 0..5u32 {
            src.push(vec![i; 900]);
        }
        let mut seen = Vec::new();
        p.turn(|g| seen.push(g[0]));
        src.push(vec![9; 1]);
        while p.turn(|g| seen.push(g[0])).groups > 0 {}
        assert_eq!(seen, [0, 1, 2, 3, 4, 9]);
    }

    #[test]
    fn a_producer_faster_than_the_pump_keeps_its_backlog() {
        let (src, mut p) = pump();
        for i in 0..3u32 {
            src.push(vec![i; 2000]);
        }
        p.turn(|_| {});
        src.push(vec![9]);
        assert_eq!(p.turn(|_| {}).pending, 1);
        assert_eq!(src.0.lock().unwrap().len(), 1, "not taken yet");
        let mut seen = Vec::new();
        while p.turn(|g| seen.push(g[0])).groups > 0 {}
        assert_eq!(seen, [2, 9]);
    }

    #[tokio::test(start_paused = true)]
    async fn run_waits_for_wakes_and_keeps_the_floor() {
        let (src, p) = pump();
        let turns = Arc::new(Mutex::new(Vec::new()));
        let t = Arc::clone(&turns);
        let src2 = Arc::clone(&src);
        let runner = tokio::spawn(async move {
            p.run_timed(
                move |p| {
                    let out = p.turn(|_| {});
                    let mut t = t.lock().unwrap();
                    t.push((tokio::time::Instant::now(), out.groups));
                    t.iter().map(|x| x.1).sum::<usize>() < 3
                },
                tokio::time::sleep,
                || tokio::time::Instant::now().into_std(),
            )
            .await;
        });
        for _ in 0..3 {
            src2.push(vec![1]);
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        runner.await.unwrap();
        let turns = turns.lock().unwrap();
        assert!(turns.len() >= 2, "the burst was coalesced into fewer turns");
        for w in turns.windows(2) {
            assert!(w[1].0 - w[0].0 >= Duration::from_millis(8));
        }
        // A wake that arrived during the floor sleep was not lost.
        let total: usize = turns.iter().map(|t| t.1).sum();
        assert_eq!(total, 3);
    }
}
