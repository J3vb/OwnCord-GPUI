//! Quitting runs the whole shutdown sequence (section 3.6): a sign-out
//! still removing keychain entries when the quit starts finishes first,
//! although each keychain call takes longer than GPUI's 200 ms quit budget
//! (G-131); the watchdog is armed from the start and the runtime is shut
//! down last.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

use gpui::TestAppContext;
use owncord_app::app::install_quit;
use owncord_app::platform::{MainWindow, window_closed};
use owncord_bridge::{Quit, QuitPhase, RuntimeSlot, Tokio};
use owncord_client::test_support::SlowAccount;
use owncord_client::types::{ConnectionState, SecretString, UserId};
use owncord_client::{Client, ClientTimings, ConnectParams, TeardownKind};
use owncord_testserver::{FakeServer, MemConnector};
use owncord_voice::UnavailableEngine;

const TOKEN: &str = "device-a";
/// Each keychain call: longer than GPUI's quit budget.
const KEYCHAIN_DELAY: Duration = Duration::from_millis(300);

struct Running {
    client: Client,
    account: Arc<SlowAccount>,
    hung: Arc<AtomicBool>,
}

/// Real time: the client runs on a real runtime.
fn pause(d: Duration) {
    let (_tx, rx) = sync_channel::<()>(1);
    let _ = rx.recv_timeout(d);
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        pause(Duration::from_millis(5));
    }
}

/// Starts the client with the app's quit path, connects a session whose
/// account sits in a slow keychain and starts its sign-out; returns once
/// the sign-out is removing keychain entries.
fn signing_out(cx: &mut TestAppContext) -> Running {
    // Real runtime threads wake test tasks: allowed once parking is.
    cx.executor().allow_parking();
    let slot = RuntimeSlot::build().unwrap();
    let rt = slot.handle().unwrap();
    let client = {
        let _enter = rt.enter();
        let (engine, outputs) = UnavailableEngine::start();
        Client::start(engine, outputs, ClientTimings::default(), || {}).unwrap()
    };
    let handle = client.handle();
    let hung = Arc::new(AtomicBool::new(false));
    let h = Arc::clone(&hung);
    cx.update(|cx| {
        Tokio::init(cx, slot);
        install_quit(
            handle.clone(),
            Box::pin(std::future::ready(())),
            Box::pin(std::future::ready(())),
            Box::new(move || h.store(true, Ordering::SeqCst)),
            cx,
        );
        // Or the app ends with its last window, also when it is meant to stay
        // in the tray (G-769). The test platform's own quit does nothing.
        assert_eq!(cx.quit_mode(), gpui::QuitMode::Explicit);
    });

    let server = FakeServer::new();
    server.add_account(TOKEN, 7, "me");
    let account = Arc::new(SlowAccount::new(
        KEYCHAIN_DELAY,
        UserId::new(7).unwrap(),
        "chat.example",
    ));
    let mut params = ConnectParams::over_connector(
        format!("fake/{TOKEN}"),
        Arc::new(MemConnector::new(server.clone())),
        server.history(),
        SecretString::from(TOKEN),
    );
    params.account = Some(account.data());
    let (tx, rx) = sync_channel(1);
    rt.spawn(async move {
        let session = handle.connect(params).await.unwrap();
        let mut state = handle.connection_state(session).unwrap();
        let _ = state
            .wait_for(|s| matches!(s, ConnectionState::Connected { .. }))
            .await;
        // The sign-out runs as its own task; nobody waits for it.
        let h = handle.clone();
        tokio::spawn(async move { h.teardown(session, TeardownKind::SignOut).await });
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    wait("the first keychain delete", || {
        account.deletes_started() > 0
    });
    assert_eq!(
        account.stored(),
        ["token", "password", "outboxkey", "identity"],
        "the sign-out is still in its keychain step"
    );
    Running {
        client,
        account,
        hung,
    }
}

fn stopped(cx: &mut TestAppContext) -> bool {
    cx.run_until_parked();
    matches!(cx.update(|cx| Quit::phase(cx)), Some(QuitPhase::Stopped(_)))
}

#[gpui::test]
fn closing_the_app_finishes_a_sign_out_first(cx: &mut TestAppContext) {
    let run = signing_out(cx);
    // A window of the call does not keep the app without its main window.
    let main = cx.add_window(|_, _| gpui::Empty);
    let _call = cx.add_window(|_, _| gpui::Empty);
    cx.update(|cx| MainWindow::opened(Some(main.into()), cx));
    main.update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.update(|cx| window_closed(cx, main.window_id()));
    cx.update(|cx| {
        assert_eq!(Quit::phase(cx), Some(QuitPhase::Stopping));
        assert!(Quit::watchdog_armed(cx), "armed when the quit starts");
    });
    let end = Instant::now() + Duration::from_secs(10);
    while !stopped(cx) {
        assert!(Instant::now() < end, "the quit did not finish");
        pause(Duration::from_millis(5));
    }
    assert_eq!(
        run.account.stored(),
        ["identity"],
        "the sign-out removed its entries before the runtime stopped"
    );
    cx.update(|cx| {
        assert!(!cx.has_global::<Tokio>(), "the runtime was shut down");
        assert!(
            !Quit::watchdog_armed(cx),
            "disarmed once the runtime is down"
        );
    });
    assert!(!run.hung.load(Ordering::SeqCst));
    drop(run.client);
}

/// The platform ends the app without the app's request: GPUI's quit
/// handler runs the same sequence and returns only when it finished.
#[gpui::test]
fn a_platform_quit_finishes_a_sign_out_first(cx: &mut TestAppContext) {
    let run = signing_out(cx);
    cx.update(|cx| cx.shutdown());
    assert_eq!(run.account.stored(), ["identity"]);
    cx.update(|cx| {
        assert!(!cx.has_global::<Tokio>());
        assert!(matches!(Quit::phase(cx), Some(QuitPhase::Stopped(_))));
    });
    assert!(!run.hung.load(Ordering::SeqCst));
    drop(run.client);
}
