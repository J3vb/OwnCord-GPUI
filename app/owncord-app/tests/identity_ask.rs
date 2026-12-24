//! A join on a PC without a password store (UI-185), from the click to the
//! join that reaches the server.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

use feat_chat::ChatActions as _;
use gpui::{AppContext as _, Entity, TestAppContext};
use owncord_app::actions::chat::ClientChat;
use owncord_app::actions::connect::ClientConnect;
use owncord_bridge::{RuntimeSlot, Tokio};
use owncord_client::test_support::{signed_in_as, steps_without_store};
use owncord_client::types::{ChannelId, ConnectionState, SecretString, SessionId, UserId};
use owncord_client::{
    AppPaths, Client, ClientTimings, ConnectParams, PeerPinStore, ProfileStore, TeardownKind,
};
use owncord_testserver::{FakeServer, MemConnector};
use owncord_viewmodel::{IdentityAsk, TimeZone, ViewModels};
use owncord_voice::UnavailableEngine;

const TOKEN: &str = "device-a";

/// Runs the app until `done`, within 10 seconds.
fn until(cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    let (_tx, rx) = sync_channel::<()>(1);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        let _ = rx.recv_timeout(Duration::from_millis(5));
    }
}

fn ask(models: &Entity<ViewModels>, cx: &mut TestAppContext) -> Option<IdentityAsk> {
    cx.update(|cx| models.read(cx).voice.read(cx).identity_ask())
}

#[gpui::test]
#[expect(
    clippy::disallowed_methods,
    reason = "waits for the client and reads what it kept"
)]
fn a_join_asks_for_a_place_for_the_key_and_goes_on(cx: &mut TestAppContext) {
    // Real runtime threads wake test tasks: allowed once parking is.
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("oc-app-key-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let paths = AppPaths::from_root(&root);
    let slot = RuntimeSlot::build().unwrap();
    let rt = slot.handle().unwrap();
    let client = {
        let _enter = rt.enter();
        let (engine, outputs) = UnavailableEngine::start();
        Client::start(engine, outputs, ClientTimings::default(), || {}).unwrap()
    };
    let handle = client.handle();
    handle.set_peer_pins(PeerPinStore::in_memory());
    let server = FakeServer::new();
    server.add_account(TOKEN, 7, "me");
    let (tx, rx) = sync_channel(1);
    let params = ConnectParams::over_connector(
        format!("fake/{TOKEN}"),
        Arc::new(MemConnector::new(server.clone())),
        server.history(),
        SecretString::from(TOKEN),
    );
    let (h, own_paths) = (handle.clone(), paths.clone());
    rt.spawn(async move {
        let steps = steps_without_store(own_paths).await;
        let session = h.connect(params).await.unwrap();
        signed_in_as(&h, session, "chat.example:443", UserId::new(7).unwrap());
        let mut state = h.connection_state(session).unwrap();
        let _ = state
            .wait_for(|s| matches!(s, ConnectionState::Connected { .. }))
            .await;
        let _ = tx.send((steps, session));
    });
    let (steps, session): (_, SessionId) = rx.recv_timeout(Duration::from_secs(10)).unwrap();

    let (models, chat) = cx.update(|cx| {
        Tokio::init(cx, slot);
        owncord_ui::init(cx);
        let models = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        let connect =
            ClientConnect::with_steps(handle.clone(), steps, Arc::new(ProfileStore::new(None)));
        let chat = ClientChat {
            client: handle.clone(),
            connect,
            models: models.downgrade(),
        };
        (models, chat)
    });
    let channel = ChannelId::new(10).unwrap();
    let joins = || server.client_frames_of(TOKEN, "voice_join").len();
    let voice = cx.update(|cx| models.read(cx).voice.clone());

    // No: nothing is kept, and the next join asks again.
    for _ in 0..2 {
        cx.update(|cx| chat.join_voice(session, channel, cx));
        until(cx, "the question", |cx| ask(&models, cx).is_some());
        assert_eq!(ask(&models, cx).unwrap().channel, channel);
        voice.update(cx, |v, _| v.identity_closed());
    }
    cx.update(|cx| chat.keep_identity_key(cx));
    cx.run_until_parked();
    assert!(!paths.sign_ins_dir().exists());
    assert!(cx.update(|cx| owncord_ui::toast::shown(cx).is_empty()));
    assert_eq!(joins(), 0);

    // Yes: the join goes on by itself.
    cx.update(|cx| chat.join_voice(session, channel, cx));
    until(cx, "the question", |cx| ask(&models, cx).is_some());
    cx.update(|cx| chat.keep_identity_key(cx));
    until(cx, "the join", |_| joins() == 1);
    assert_eq!(ask(&models, cx), None);
    assert!(paths.sign_ins_dir().exists());

    rt.block_on(client.handle().teardown(session, TeardownKind::Forget));
    let _ = std::fs::remove_dir_all(&root);
}
