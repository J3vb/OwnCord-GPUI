//! How the app ends, and how it answers a later launch meanwhile.

use gpui::App;
use owncord_bridge::{Quit, QuitSteps, ShutdownPlan, spawn_tokio};
use owncord_client::ClientHandle;
use owncord_client::platform::{self as os, InstanceLock};

/// How long after the start the link handler is looked at.
const REGISTER_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

/// Serves later launches (design note section 2) and, in release builds,
/// registers this binary as the `owncord-next://` handler a little later.
/// Runs inside the runtime's context.
pub(super) fn serve_later_launches(
    lock: &InstanceLock,
    events: os::PlatformEventSender,
    cx: &mut App,
) {
    match lock.serve(os::instance_handler(events)) {
        Ok(server) => {
            // Every quit path, not only the app's own requests.
            let switch = server.shutdown_switch();
            Quit::on_start(cx, move || switch.begin_shutdown());
            crate::desktop::keep_serving(server, cx);
        }
        Err(e) => tracing::warn!(error = %e, "later launches will not reach this instance"),
    }
    if cfg!(debug_assertions) {
        return;
    }
    if let Ok(exe) = os::program() {
        // detached: ends by itself; without it the next start repairs the entry.
        tokio::task::spawn_blocking(os::repair_login_entry);
        // detached: ends by itself; without it the next start registers the handler.
        tokio::spawn(async move {
            // The desktop's tool for it is a slow script: not beside the
            // first window.
            tokio::time::sleep(REGISTER_AFTER).await;
            match os::register_link_handler(&exe).await {
                Ok(r) => tracing::debug!(?r, "link handler registration"),
                Err(e) => tracing::warn!(error = %e, "could not register the link handler"),
            }
        });
    }
}

/// The watchdog's action (section 3.6 step 6).
#[expect(clippy::exit, reason = "the orderly way out hangs")]
pub(super) fn exit_after_hang() {
    tracing::error!("shutdown did not finish in time; exiting");
    #[expect(
        clippy::disallowed_methods,
        reason = "the last thing this process does; the log has its own writer thread"
    )]
    std::thread::sleep(crate::process::logging::FLUSH);
    // An update or a reset that asked for a restart gets it here too.
    if let Err(e) = crate::process::restart::start_if_wanted() {
        tracing::error!(error = %e, "the app did not start again");
    }
    std::process::exit(1);
}

/// Wires the quit path (section 3.6): closing the last window without a
/// live tray (D-42) quits through the bridge's shutdown sequence, which runs the client's shutdown
/// (step 2, then `sign_ins`, the log out of what was not to be remembered,
/// in what is left of its budget), the persist stop (step 3: `persist`, which flushes the voice
/// peer pins before it stops the writer) and the runtime's shutdown
/// (step 5) before GPUI quits; `on_hang` is the watchdog's action (step 6).
/// GPUI's own quit handlers get 200 ms (G-131), so the sequence runs before
/// `App::quit`, not inside its handler.
pub fn install_quit(
    client: ClientHandle,
    sign_ins: owncord_bridge::StepFuture,
    persist: owncord_bridge::StepFuture,
    on_hang: Box<dyn FnOnce() + Send>,
    cx: &mut App,
) {
    Quit::install(
        cx,
        ShutdownPlan::default(),
        QuitSteps {
            client: Box::new(move |budget| {
                Box::pin(async move {
                    let start = tokio::time::Instant::now();
                    let report = client.shutdown_within(budget).await;
                    if report.aborted {
                        tracing::warn!(?report, "shutdown cut a teardown at its deadline");
                    }
                    let left = budget.saturating_sub(start.elapsed());
                    if tokio::time::timeout(left, sign_ins).await.is_err() {
                        tracing::warn!("a server did not answer the log out at quit");
                    }
                })
            }),
            persist,
            on_hang,
        },
    );
    // `window_closed` alone decides what the last window's close does; by
    // itself GPUI would quit, also with the app meant to stay in the tray.
    cx.set_quit_mode(gpui::QuitMode::Explicit);
    cx.on_window_closed(crate::window::main::window_closed)
        .detach();
    let terminated = spawn_tokio(cx, os::terminate_requested());
    cx.spawn(async move |cx| {
        if terminated.await.is_ok() {
            cx.update(Quit::request);
        }
    })
    .detach();
}
