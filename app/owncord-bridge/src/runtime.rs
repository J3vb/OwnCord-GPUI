//! The tokio runtime as a GPUI global and `spawn_tokio` (section 3.2).
//!
//! GPUI executors are not tokio: a future that needs the tokio reactor must
//! run on tokio. `spawn_tokio` spawns there and awaits the `JoinHandle` on
//! the GPUI background executor; a `JoinHandle` needs only a waker, not a
//! reactor. Dropping the GPUI task drops the [`TokioTask`], which aborts
//! the tokio task.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::runtime::{Handle, Runtime};
use tokio::task::JoinHandle;

/// The tokio task was aborted, panicked, or the runtime is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("task cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// A tokio task that is aborted when this future is dropped.
#[derive(Debug)]
pub struct TokioTask<T> {
    handle: JoinHandle<T>,
}

impl<T: Send + 'static> TokioTask<T> {
    /// Spawns `fut` on `rt`.
    pub fn spawn(rt: &Handle, fut: impl Future<Output = T> + Send + 'static) -> Self {
        Self {
            handle: rt.spawn(fut),
        }
    }
}

impl<T> Future for TokioTask<T> {
    type Output = Result<T, Cancelled>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.handle)
            .poll(cx)
            .map(|r| r.map_err(|_| Cancelled))
    }
}

impl<T> Drop for TokioTask<T> {
    fn drop(&mut self) {
        // No effect once the task finished.
        self.handle.abort();
    }
}

/// Holds the runtime until shutdown. Built in `main` before GPUI starts.
#[derive(Debug)]
pub struct RuntimeSlot {
    runtime: Option<Runtime>,
}

impl RuntimeSlot {
    /// The production runtime: `min(4, cores)` workers named `oc-rt-*`, 32
    /// blocking threads (section 3.1).
    ///
    /// # Errors
    ///
    /// The I/O error when the runtime cannot start.
    pub fn build() -> std::io::Result<Self> {
        let workers = std::thread::available_parallelism()
            .map(std::num::NonZero::get)
            .unwrap_or(2)
            .min(4);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .max_blocking_threads(32)
            .thread_name("oc-rt")
            .enable_all()
            .build()?;
        Ok(Self::new(rt))
    }

    /// Wraps an existing runtime.
    pub fn new(runtime: Runtime) -> Self {
        Self {
            runtime: Some(runtime),
        }
    }

    /// The runtime handle, until shutdown.
    pub fn handle(&self) -> Option<Handle> {
        self.runtime.as_ref().map(|r| r.handle().clone())
    }

    /// Shutdown step 5: stops the runtime, waiting at most `timeout` for
    /// blocking tasks. Idempotent. Must not run inside the runtime.
    pub fn shutdown(&mut self, timeout: Duration) {
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_timeout(timeout);
        }
    }
}

/// The GPUI global holding the runtime.
#[derive(Debug)]
pub struct Tokio(pub RuntimeSlot);

impl gpui::Global for Tokio {}

impl Tokio {
    /// Stores the runtime in the app.
    pub fn init(cx: &mut gpui::App, slot: RuntimeSlot) {
        cx.set_global(Self(slot));
    }

    /// Takes the runtime out of the app and shuts it down (section 3.6
    /// step 5).
    pub fn shutdown(cx: &mut gpui::App, timeout: Duration) {
        if cx.has_global::<Self>() {
            let mut t = cx.remove_global::<Self>();
            t.0.shutdown(timeout);
        }
    }

    /// Stands in for a runtime in a test: from now on [`spawn_tokio`] runs its
    /// work on the test's own executor, so it answers in a fixed order and on
    /// the test's clock. Such work must not need tokio's timer or sockets.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_tests(cx: &mut gpui::App) {
        cx.set_global(OnTestExecutor);
    }
}

#[cfg(any(test, feature = "test-support"))]
struct OnTestExecutor;

#[cfg(any(test, feature = "test-support"))]
impl gpui::Global for OnTestExecutor {}

/// Spawns `fut` on tokio; the returned GPUI task resolves with its output
/// and aborts it when dropped. Without a runtime it resolves to
/// [`Cancelled`] at once.
pub fn spawn_tokio<T: Send + 'static>(
    cx: &gpui::App,
    fut: impl Future<Output = T> + Send + 'static,
) -> gpui::Task<Result<T, Cancelled>> {
    #[cfg(any(test, feature = "test-support"))]
    if cx.has_global::<OnTestExecutor>() {
        return cx.background_executor().spawn(async move { Ok(fut.await) });
    }
    match cx.try_global::<Tokio>().and_then(|t| t.0.handle()) {
        Some(h) => cx.background_executor().spawn(TokioTask::spawn(&h, fut)),
        None => gpui::Task::ready(Err(Cancelled)),
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct SetOnDrop(Arc<AtomicBool>);
    impl Drop for SetOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn dropping_the_task_aborts_the_tokio_task() {
        let dropped = Arc::new(AtomicBool::new(false));
        let guard = SetOnDrop(Arc::clone(&dropped));
        let t = TokioTask::spawn(&Handle::current(), async move {
            let _g = guard;
            std::future::pending::<()>().await;
        });
        tokio::task::yield_now().await;
        drop(t);
        for _ in 0..100 {
            if dropped.load(Ordering::SeqCst) {
                return;
            }
            tokio::task::yield_now().await;
        }
        panic!("the tokio task was not aborted");
    }

    #[tokio::test]
    async fn output_and_panics_are_reported() {
        let t = TokioTask::spawn(&Handle::current(), async { 7 });
        assert_eq!(t.await, Ok(7));
        let t = TokioTask::spawn(&Handle::current(), async {
            panic!("boom");
        });
        assert_eq!(t.await, Err::<(), _>(Cancelled));
    }

    #[gpui::test]
    async fn a_test_can_do_without_a_runtime(cx: &mut gpui::TestAppContext) {
        let second = Duration::from_secs(1);
        let spawn = |cx: &mut gpui::App| {
            let clock = cx.background_executor().clone();
            spawn_tokio(cx, async move {
                clock.timer(second).await;
                7
            })
        };
        assert_eq!(cx.update(spawn).await, Err(Cancelled));
        cx.update(Tokio::for_tests);
        let task = cx.update(spawn);
        cx.run_until_parked();
        assert!(!task.is_ready(), "it waits for the test's clock");
        cx.executor().advance_clock(second);
        assert_eq!(task.await, Ok(7));
    }

    #[test]
    fn shutdown_is_bounded_and_idempotent() {
        let mut slot = RuntimeSlot::build().unwrap();
        let h = slot.handle().unwrap();
        // A blocking task that never ends cannot hold shutdown.
        let (_tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
        h.spawn_blocking(move || {
            let _ = rx.recv();
        });
        let start = std::time::Instant::now();
        slot.shutdown(Duration::from_millis(100));
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(slot.handle().is_none());
        slot.shutdown(Duration::from_millis(100));
    }
}
