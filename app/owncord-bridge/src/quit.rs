//! The app's quit path (section 3.6): GPUI glue over [`run_shutdown`],
//! [`Watchdog`] and [`Tokio::shutdown`].
//!
//! gpui 0.3.0 gives `on_app_quit` handlers 200 ms and then drops their
//! futures (G-131), much less than the shutdown steps may take. So the app
//! does not start a quit with `App::quit`: it calls [`Quit::request`], which
//! closes the windows (step 1), arms the watchdog, runs steps 2-3 on the
//! runtime, shuts the runtime down (step 5), and only then calls
//! `App::quit`; the watchdog is disarmed once step 5 is done. A quit that reaches `on_app_quit` first (the platform ended
//! the app) runs the same steps from that handler, which waits for them on
//! the UI thread before it returns: the windows are gone by then, and the
//! watchdog bounds the wait.

use std::future::Future;
use std::pin::Pin;
use std::sync::mpsc::{Receiver, sync_channel};
use std::time::Duration;

use gpui::App;
use tokio::task::JoinHandle;

use crate::runtime::Tokio;
use crate::shutdown::{CLIENT_BACKSTOP, ShutdownPlan, ShutdownReport, Watchdog, run_shutdown};

/// A step future of the shutdown sequence.
pub type StepFuture = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Step 2: given its budget, returns the client's shutdown (in the app:
/// `ClientHandle::shutdown_within`).
pub type ClientStep = Box<dyn FnOnce(Duration) -> StepFuture + Send>;

/// How much longer than steps 2-3 the fallback path waits for them.
const FALLBACK_SLACK: Duration = Duration::from_millis(100);

/// What the shutdown sequence runs.
pub struct QuitSteps {
    /// Step 2.
    pub client: ClientStep,
    /// Step 3: the persist writer's stop.
    pub persist: StepFuture,
    /// Step 6: what the watchdog does when the sequence hangs (in the app:
    /// `process::exit`). Runs on the watchdog thread.
    pub on_hang: Box<dyn FnOnce() + Send>,
}

impl std::fmt::Debug for QuitSteps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuitSteps").finish_non_exhaustive()
    }
}

/// Where the quit sequence is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitPhase {
    /// No quit requested.
    Running,
    /// The windows are closed and steps 2-3 run.
    Stopping,
    /// Steps 2-5 finished (or were cut); `App::quit` was called.
    Stopped(ShutdownReport),
}

/// The quit sequence, a GPUI global.
pub struct Quit {
    plan: ShutdownPlan,
    steps: Option<QuitSteps>,
    phase: QuitPhase,
    watchdog: Option<Watchdog>,
    done: Option<Receiver<ShutdownReport>>,
    on_start: Vec<Box<dyn FnOnce()>>,
}

impl std::fmt::Debug for Quit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Quit")
            .field("phase", &self.phase)
            .finish_non_exhaustive()
    }
}

impl gpui::Global for Quit {}

enum Start {
    Started(JoinHandle<ShutdownReport>),
    AlreadyStarted,
    NoRuntime,
}

impl Quit {
    /// Installs the sequence and the `on_app_quit` fallback. Call once,
    /// after [`Tokio::init`].
    pub fn install(cx: &mut App, plan: ShutdownPlan, steps: QuitSteps) {
        cx.set_global(Self {
            plan,
            steps: Some(steps),
            phase: QuitPhase::Running,
            watchdog: None,
            done: None,
            on_start: Vec::new(),
        });
        cx.on_app_quit(|cx| {
            Self::on_app_quit(cx);
            std::future::ready(())
        })
        .detach();
    }

    /// Runs `f` on the UI thread the moment a quit starts, on every path
    /// (a request, the last window closing, or the platform quitting), or
    /// at once if one has already started. Ignored before
    /// [`Quit::install`].
    pub fn on_start(cx: &mut App, f: impl FnOnce() + 'static) {
        if !cx.has_global::<Self>() {
            return;
        }
        let q = cx.global_mut::<Self>();
        if q.phase == QuitPhase::Running {
            q.on_start.push(Box::new(f));
        } else {
            f();
        }
    }

    /// Where the sequence is; `None` before [`Quit::install`].
    pub fn phase(cx: &App) -> Option<QuitPhase> {
        cx.try_global::<Self>().map(|q| q.phase)
    }

    /// Whether the watchdog is armed and has not fired.
    pub fn watchdog_armed(cx: &App) -> bool {
        cx.try_global::<Self>()
            .and_then(|q| q.watchdog.as_ref())
            .is_some_and(|w| !w.fired())
    }

    /// Quits through the shutdown sequence: closes every window, arms the
    /// watchdog, runs steps 2-3 on the runtime, then steps 5 and `App::quit`
    /// on the UI thread. Later calls do nothing.
    pub fn request(cx: &mut App) {
        let started = Self::start(cx);
        if matches!(started, Start::AlreadyStarted) {
            return;
        }
        for window in cx.windows() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        match started {
            Start::Started(join) => {
                // Awaited on the background executor, as `spawn_tokio` does;
                // the tokio task is not aborted when this is dropped, so the
                // fallback path can still wait for it.
                let joined = cx.background_executor().spawn(join);
                cx.spawn(async move |cx| {
                    let report = joined.await.unwrap_or_default();
                    cx.update(|cx| {
                        if Self::finish(cx, report) {
                            cx.quit();
                        }
                    });
                })
                .detach();
            }
            Start::NoRuntime => {
                if Self::finish(cx, ShutdownReport::default()) {
                    cx.quit();
                }
            }
            Start::AlreadyStarted => {}
        }
    }

    /// Arms the watchdog and spawns steps 2-3, once.
    fn start(cx: &mut App) -> Start {
        let rt = cx.try_global::<Tokio>().and_then(|t| t.0.handle());
        if !cx.has_global::<Self>() {
            return Start::NoRuntime;
        }
        let q = cx.global_mut::<Self>();
        if q.phase != QuitPhase::Running {
            return Start::AlreadyStarted;
        }
        q.phase = QuitPhase::Stopping;
        for f in std::mem::take(&mut q.on_start) {
            f();
        }
        let Some(steps) = q.steps.take() else {
            return Start::NoRuntime;
        };
        let plan = q.plan;
        // Step 6: armed before anything can hang.
        match Watchdog::arm(plan.watchdog, steps.on_hang) {
            Ok(w) => q.watchdog = Some(w),
            Err(e) => tracing::error!(error = %e, "the shutdown watchdog did not start"),
        }
        let Some(rt) = rt else {
            return Start::NoRuntime;
        };
        let (tx, rx) = sync_channel(1);
        q.done = Some(rx);
        let h = rt.clone();
        Start::Started(rt.spawn(async move {
            let report = run_shutdown(&h, plan, steps.client, steps.persist).await;
            let _ = tx.try_send(report);
            report
        }))
    }

    /// Step 5 and the final phase, then the watchdog disarmed: it bounds
    /// steps 2-5 only, so the drops and log flush after GPUI returns are
    /// never cut. Returns whether this call finished the sequence (false
    /// when it had finished already).
    fn finish(cx: &mut App, report: ShutdownReport) -> bool {
        if !cx.has_global::<Self>() {
            return false;
        }
        let q = cx.global_mut::<Self>();
        if matches!(q.phase, QuitPhase::Stopped(_)) {
            return false;
        }
        q.phase = QuitPhase::Stopped(report);
        q.done = None;
        let runtime = q.plan.runtime;
        Tokio::shutdown(cx, runtime);
        if let Some(dog) = cx.global_mut::<Self>().watchdog.take()
            && dog.disarm()
        {
            tracing::warn!("the shutdown watchdog fired before the sequence finished");
        }
        true
    }

    /// The platform quit without [`Quit::request`] (or while it runs):
    /// run or finish the sequence here, waiting on this thread.
    fn on_app_quit(cx: &mut App) {
        if let Start::NoRuntime = Self::start(cx) {
            Self::finish(cx, ShutdownReport::default());
            return;
        }
        if !cx.has_global::<Self>() {
            return;
        }
        let q = cx.global_mut::<Self>();
        let wait = q.plan.client + CLIENT_BACKSTOP + q.plan.persist + FALLBACK_SLACK;
        let report = q
            .done
            .take()
            .and_then(|rx| rx.recv_timeout(wait).ok())
            .unwrap_or_default();
        Self::finish(cx, report);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use gpui::TestAppContext;

    use super::*;
    use crate::runtime::RuntimeSlot;

    /// Longer than gpui's 200 ms `on_app_quit` budget (G-131).
    const SLOW: Duration = Duration::from_millis(400);

    type Log = Arc<Mutex<Vec<&'static str>>>;

    fn install(cx: &mut TestAppContext) -> (Log, Arc<AtomicBool>) {
        install_with(cx, ShutdownPlan::default())
    }

    fn install_with(cx: &mut TestAppContext, plan: ShutdownPlan) -> (Log, Arc<AtomicBool>) {
        let log: Log = Arc::default();
        let hung = Arc::new(AtomicBool::new(false));
        let (l1, l2, h) = (Arc::clone(&log), Arc::clone(&log), Arc::clone(&hung));
        let steps = QuitSteps {
            client: Box::new(move |_budget| {
                Box::pin(async move {
                    tokio::time::sleep(SLOW).await;
                    l1.lock().unwrap().push("client");
                })
            }),
            persist: Box::pin(async move { l2.lock().unwrap().push("persist") }),
            on_hang: Box::new(move || h.store(true, Ordering::SeqCst)),
        };
        // Real runtime threads wake test tasks: allowed once parking is.
        cx.executor().allow_parking();
        cx.update(|cx| {
            Tokio::init(cx, RuntimeSlot::build().unwrap());
            Quit::install(cx, plan, steps);
        });
        (log, hung)
    }

    /// Waits in real time (the steps run on a real runtime) while the test
    /// executor runs what they wake.
    fn until_stopped(cx: &mut TestAppContext) -> ShutdownReport {
        let end = Instant::now() + Duration::from_secs(10);
        let (_tx, rx) = sync_channel::<()>(1);
        loop {
            cx.run_until_parked();
            if let Some(QuitPhase::Stopped(r)) = cx.update(|cx| Quit::phase(cx)) {
                return r;
            }
            assert!(Instant::now() < end, "the quit sequence did not finish");
            let _ = rx.recv_timeout(Duration::from_millis(10));
        }
    }

    #[gpui::test]
    fn a_requested_quit_runs_every_step_before_the_runtime_stops(cx: &mut TestAppContext) {
        let (log, hung) = install(cx);
        cx.update(Quit::request);
        cx.update(|cx| {
            assert_eq!(Quit::phase(cx), Some(QuitPhase::Stopping));
            assert!(Quit::watchdog_armed(cx), "armed at step 1");
            assert!(cx.has_global::<Tokio>());
        });
        let report = until_stopped(cx);
        assert!(report.client_done && report.persist_done, "{report:?}");
        assert_eq!(*log.lock().unwrap(), ["client", "persist"]);
        cx.update(|cx| {
            assert!(!cx.has_global::<Tokio>(), "step 5 took the runtime out");
            assert!(!Quit::watchdog_armed(cx), "disarmed once step 5 is done");
            // A second request changes nothing.
            Quit::request(cx);
            assert!(matches!(Quit::phase(cx), Some(QuitPhase::Stopped(_))));
        });
        assert!(!hung.load(Ordering::SeqCst));
    }

    /// A finished sequence leaves no watchdog behind: its deadline passing
    /// afterwards (while the process drops its state and flushes the log)
    /// does not fire it.
    #[gpui::test]
    fn the_watchdog_does_not_fire_after_the_sequence_finished(cx: &mut TestAppContext) {
        let watchdog = SLOW + Duration::from_secs(1);
        let (_log, hung) = install_with(
            cx,
            ShutdownPlan {
                watchdog,
                ..ShutdownPlan::default()
            },
        );
        let started = Instant::now();
        cx.update(Quit::request);
        let report = until_stopped(cx);
        assert!(report.client_done && report.persist_done, "{report:?}");
        assert!(started.elapsed() < watchdog, "finished inside the deadline");
        cx.update(|cx| assert!(!Quit::watchdog_armed(cx)));
        let (_tx, rx) = sync_channel::<()>(1);
        let _ = rx.recv_timeout(watchdog + Duration::from_millis(300) - started.elapsed());
        assert!(
            !hung.load(Ordering::SeqCst),
            "fired after the sequence ended"
        );
    }

    /// The platform quits without a request: the `on_app_quit` handler
    /// runs the steps itself, past gpui's 200 ms budget.
    #[gpui::test]
    fn a_platform_quit_still_runs_every_step(cx: &mut TestAppContext) {
        let (log, hung) = install(cx);
        let started = Instant::now();
        cx.update(|cx| cx.shutdown());
        assert!(started.elapsed() >= SLOW);
        assert_eq!(*log.lock().unwrap(), ["client", "persist"]);
        cx.update(|cx| {
            assert!(!cx.has_global::<Tokio>());
            assert!(matches!(
                Quit::phase(cx),
                Some(QuitPhase::Stopped(ShutdownReport {
                    client_done: true,
                    persist_done: true
                }))
            ));
        });
        assert!(!hung.load(Ordering::SeqCst));
    }

    /// A platform quit that arrives while a requested quit runs waits for
    /// the same steps instead of starting them again.
    #[gpui::test]
    fn a_platform_quit_during_a_request_waits_for_it(cx: &mut TestAppContext) {
        let (log, _hung) = install(cx);
        cx.update(Quit::request);
        cx.update(|cx| cx.shutdown());
        assert_eq!(*log.lock().unwrap(), ["client", "persist"]);
        cx.update(|cx| {
            assert!(!cx.has_global::<Tokio>());
            assert!(matches!(Quit::phase(cx), Some(QuitPhase::Stopped(_))));
        });
        // The request's own task finds the sequence finished.
        cx.run_until_parked();
    }

    fn count_hook(cx: &mut TestAppContext) -> Arc<std::sync::atomic::AtomicUsize> {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c = Arc::clone(&calls);
        cx.update(|cx| Quit::on_start(cx, move || _ = c.fetch_add(1, Ordering::SeqCst)));
        calls
    }

    /// An `on_start` hook runs once when a requested quit starts; one added
    /// after the start runs at once.
    #[gpui::test]
    fn start_hooks_run_once_on_a_request(cx: &mut TestAppContext) {
        let (_log, _hung) = install(cx);
        let calls = count_hook(cx);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        cx.update(Quit::request);
        cx.update(Quit::request);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let late = count_hook(cx);
        assert_eq!(late.load(Ordering::SeqCst), 1, "a late hook runs at once");
        until_stopped(cx);
    }

    /// The platform quitting on its own runs the hooks too.
    #[gpui::test]
    fn start_hooks_run_on_a_platform_quit(cx: &mut TestAppContext) {
        let (_log, _hung) = install(cx);
        let calls = count_hook(cx);
        cx.update(|cx| cx.shutdown());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
