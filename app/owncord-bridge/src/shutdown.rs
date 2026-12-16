//! Process shutdown sequencing (section 3.6): the client's teardown, then
//! the persist writer's stop, each bounded; the runtime is shut down by
//! the caller after this returns (it must not run inside the runtime). The
//! client step receives its budget and keeps to it itself (teardowns, then
//! the voice engine closed, within one deadline); the bridge abandons it
//! only as a backstop, [`CLIENT_BACKSTOP`] later. A watchdog thread armed
//! at step 1 exits the process if anything hangs.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::runtime::Handle;

use crate::runtime::TokioTask;

/// How long after its budget the client step is abandoned. The client
/// keeps to the budget itself; this only bounds a client that does not.
pub const CLIENT_BACKSTOP: Duration = Duration::from_millis(250);

/// Deadlines of the shutdown steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShutdownPlan {
    /// Step 2: every session torn down (2 s), then the voice engine closed
    /// and joined (1 s), as one budget (3 s).
    pub client: Duration,
    /// Step 3: persist writer flush and close (1 s).
    pub persist: Duration,
    /// Step 5: `Runtime::shutdown_timeout` (500 ms).
    pub runtime: Duration,
    /// Step 6: the watchdog exits the process after this (5 s).
    pub watchdog: Duration,
}

impl Default for ShutdownPlan {
    fn default() -> Self {
        Self {
            client: Duration::from_secs(3),
            persist: Duration::from_secs(1),
            runtime: Duration::from_millis(500),
            watchdog: Duration::from_secs(5),
        }
    }
}

/// Which steps finished within their deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShutdownReport {
    /// The client's shutdown finished in time.
    pub client_done: bool,
    /// The persist writer stopped in time.
    pub persist_done: bool,
}

/// Runs steps 2 and 3 in order on the runtime behind `rt`, each bounded.
/// `client` is given [`ShutdownPlan::client`] as its budget (in the app:
/// `ClientHandle::shutdown_within`). A step that misses its deadline is
/// abandoned (its task is aborted) and the next step still runs.
pub async fn run_shutdown<C, F>(
    rt: &Handle,
    plan: ShutdownPlan,
    client: C,
    persist: impl Future<Output = ()> + Send + 'static,
) -> ShutdownReport
where
    C: FnOnce(Duration) -> F,
    F: Future<Output = ()> + Send + 'static,
{
    let budget = plan.client;
    let client = client(budget);
    let client_done = TokioTask::spawn(rt, async move {
        tokio::time::timeout(budget + CLIENT_BACKSTOP, client)
            .await
            .is_ok()
    })
    .await
    .unwrap_or(false);
    let persist_deadline = plan.persist;
    let persist_done = TokioTask::spawn(rt, async move {
        tokio::time::timeout(persist_deadline, persist)
            .await
            .is_ok()
    })
    .await
    .unwrap_or(false);
    ShutdownReport {
        client_done,
        persist_done,
    }
}

/// A thread that runs `on_fire` (in the app: `process::exit`) unless it is
/// disarmed before `timeout`.
#[derive(Debug)]
pub struct Watchdog {
    disarm: Option<SyncSender<()>>,
    thread: Option<JoinHandle<()>>,
    fired: Arc<AtomicBool>,
}

impl Watchdog {
    /// Arms the watchdog.
    ///
    /// # Errors
    ///
    /// The I/O error when the thread cannot start.
    pub fn arm(
        timeout: Duration,
        on_fire: impl FnOnce() + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx): (SyncSender<()>, Receiver<()>) = sync_channel(1);
        let fired = Arc::new(AtomicBool::new(false));
        let f = Arc::clone(&fired);
        let thread = std::thread::Builder::new()
            .name("oc-watchdog".to_owned())
            .spawn(move || {
                if rx.recv_timeout(timeout) == Err(RecvTimeoutError::Timeout) {
                    f.store(true, Ordering::SeqCst);
                    on_fire();
                }
            })?;
        Ok(Self {
            disarm: Some(tx),
            thread: Some(thread),
            fired,
        })
    }

    /// Whether the watchdog fired.
    pub fn fired(&self) -> bool {
        self.fired.load(Ordering::SeqCst)
    }

    /// Disarms and joins the thread. Returns whether it had fired.
    pub fn disarm(mut self) -> bool {
        self.stop()
    }

    fn stop(&mut self) -> bool {
        if let Some(tx) = self.disarm.take() {
            let _ = tx.try_send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.fired()
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: tests drive the shutdown future with Runtime::block_on"
)]
mod tests {
    use super::*;
    use crate::runtime::RuntimeSlot;
    use std::sync::Mutex;

    #[test]
    fn steps_run_in_order_with_deadlines_and_the_watchdog_stays_quiet() {
        let mut slot = RuntimeSlot::build().unwrap();
        let h = slot.handle().unwrap();
        let fired = Arc::new(AtomicBool::new(false));
        let f = Arc::clone(&fired);
        let dog = Watchdog::arm(Duration::from_secs(5), move || {
            f.store(true, Ordering::SeqCst)
        })
        .unwrap();
        let order = Arc::new(Mutex::new(Vec::new()));
        let (o1, o2) = (Arc::clone(&order), Arc::clone(&order));
        let plan = ShutdownPlan {
            client: Duration::from_millis(100),
            persist: Duration::from_millis(100),
            ..ShutdownPlan::default()
        };
        // The client hangs: its step is abandoned at the backstop and the
        // persist step still runs.
        let report = block_on(
            &h,
            run_shutdown(
                &h,
                plan,
                |_| async move {
                    o1.lock().unwrap().push("client");
                    std::future::pending::<()>().await;
                },
                async move {
                    o2.lock().unwrap().push("persist");
                },
            ),
        );
        assert_eq!(*order.lock().unwrap(), ["client", "persist"]);
        assert!(!report.client_done);
        assert!(report.persist_done);
        slot.shutdown(plan.runtime);
        assert!(!dog.disarm());
        assert!(!fired.load(Ordering::SeqCst));
    }

    /// The client step gets the plan's budget and is not abandoned while it
    /// keeps to it.
    #[test]
    fn the_client_step_runs_to_its_own_deadline() {
        let mut slot = RuntimeSlot::build().unwrap();
        let h = slot.handle().unwrap();
        let plan = ShutdownPlan {
            client: Duration::from_millis(100),
            persist: Duration::from_millis(100),
            ..ShutdownPlan::default()
        };
        let given = Arc::new(Mutex::new(None));
        let g = Arc::clone(&given);
        let report = block_on(
            &h,
            run_shutdown(
                &h,
                plan,
                move |budget| {
                    *g.lock().unwrap() = Some(budget);
                    // Uses the whole budget, as a client cut at its deadline
                    // that still closes its engine does.
                    async move { tokio::time::sleep(budget).await }
                },
                async {},
            ),
        );
        assert_eq!(*given.lock().unwrap(), Some(plan.client));
        assert!(report.client_done);
        assert!(report.persist_done);
        slot.shutdown(plan.runtime);
    }

    #[test]
    fn the_watchdog_fires_when_shutdown_hangs() {
        let fired = Arc::new(AtomicBool::new(false));
        let f = Arc::clone(&fired);
        let dog = Watchdog::arm(Duration::from_millis(50), move || {
            f.store(true, Ordering::SeqCst)
        })
        .unwrap();
        let (_tx, rx) = sync_channel::<()>(1);
        // A hung step: nothing disarms the watchdog in time.
        let _ = rx.recv_timeout(Duration::from_millis(300));
        assert!(fired.load(Ordering::SeqCst));
        assert!(dog.disarm());
    }

    /// Drives a future to completion from a plain test thread.
    fn block_on<T>(h: &Handle, fut: impl Future<Output = T>) -> T {
        h.block_on(fut)
    }
}
