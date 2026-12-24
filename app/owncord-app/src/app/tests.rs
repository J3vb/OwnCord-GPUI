//! What the start keeps running.

use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

use gpui::AppContext as _;
use owncord_viewmodel::{ConnectionBadge, TimeZone, start_pump};

use owncord_client::types::{
    DeltaSink as _, SecretString, SessionId, SharedAccumulator, WindowKey,
};
use owncord_client::{Client, ClientTimings, ConnectParams, TeardownKind};
use owncord_testserver::{FakeServer, MemConnector};
use owncord_viewmodel::fixtures;
use owncord_voice::UnavailableEngine;

use super::*;
use crate::app::follow::publish_navigation;

/// The pump the app starts, kept only by `AppTasks`, applies a group
/// pushed after the code that started it returned.
#[gpui::test]
fn the_pump_kept_for_the_app_lifetime_delivers_deltas(cx: &mut gpui::TestAppContext) {
    let wake = Arc::new(Wake::new());
    let w = Arc::clone(&wake);
    let deltas = Arc::new(SharedAccumulator::new(move || w.wake()));
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        let pump = start_pump(&m, Arc::clone(&deltas), wake, |_| {}, cx);
        keep_for_app_lifetime(vec![pump], Vec::new(), cx);
        m
    });
    cx.run_until_parked();
    let session = SessionId::new(1).unwrap();
    deltas.push(fixtures::ready(session, 5));
    cx.run_until_parked();
    cx.update(|cx| {
        let general = WindowKey(owncord_client::types::ChannelId::new(fixtures::GENERAL).unwrap());
        let window = models.update(cx, |m, cx| m.window(general, cx));
        assert_eq!(window.read(cx).len(), 5);
        assert_eq!(
            models.read(cx).shown_tree().read(cx).text_channels().len(),
            4
        );
    });
}

/// Runs the app until `done`; real time, as the client is on a real runtime.
fn until(cx: &mut gpui::TestAppContext, what: &str, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    let (_tx, rx) = sync_channel::<()>(1);
    loop {
        cx.run_until_parked();
        if cx.update(|cx| done(cx)) {
            return;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        let _ = rx.recv_timeout(Duration::from_millis(5));
    }
}

/// A server's tab shows its session's connection: what it is when the tab
/// comes, a loss, and the last state before the session is gone.
#[gpui::test]
fn a_tab_follows_the_connection_of_its_session_to_the_end(cx: &mut gpui::TestAppContext) {
    // Real runtime threads wake test tasks: allowed once parking is.
    cx.executor().allow_parking();
    let slot = RuntimeSlot::build().unwrap();
    let rt = slot.handle().unwrap();
    let client = {
        let _enter = rt.enter();
        let (engine, outputs) = UnavailableEngine::start();
        Client::start(engine, outputs, ClientTimings::default(), || {}).unwrap()
    };
    let server = FakeServer::new();
    server.add_account("device-a", 7, "me");
    let connector = Arc::new(MemConnector::new(server.clone()));
    let params = ConnectParams::over_connector(
        "fake/a".to_owned(),
        Arc::clone(&connector) as _,
        server.history(),
        SecretString::from("device-a"),
    );
    let (tx, rx) = sync_channel(1);
    let handle = client.handle();
    rt.spawn(async move { tx.send(handle.connect(params).await) });
    let session = rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();

    let handle = client.handle();
    let (servers, _watchers) = cx.update(|cx| {
        Tokio::init(cx, slot);
        let models = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        let watchers = publish_navigation(&models, &handle, cx);
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.signed_in("a", "A", session);
            cx.notify();
        });
        (servers, (models, watchers))
    });
    let shows = |cx: &App, badge| servers.read(cx).entries()[0].badge == badge;
    until(cx, "the connection", |cx| {
        shows(cx, ConnectionBadge::Connected)
    });
    connector.refuse_next_dial_full(Duration::from_secs(60));
    server.cut_all();
    until(cx, "the loss", |cx| {
        shows(cx, ConnectionBadge::Reconnecting)
    });
    rt.spawn(async move { handle.teardown(session, TeardownKind::SwitchServer).await });
    until(cx, "the end", |cx| shows(cx, ConnectionBadge::Offline));
}
