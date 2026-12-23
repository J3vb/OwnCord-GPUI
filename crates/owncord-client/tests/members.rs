//! Member frames end to end: the session decodes them, reduces them and
//! the deltas a view applies show the member list, including across a full
//! resync. The session reaches the fake server in memory under paused tokio
//! time (G-120).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use std::sync::Arc;
use std::time::Duration;

use owncord_client::{Client, ClientHandle, ClientTimings, ConnectParams};
use owncord_core::{ConnectionState, DeltaView, SessionConfig};
use owncord_proto::payloads::UserStatus;
use owncord_proto::{SessionId, UserId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;
use serde_json::json;
use tokio::time::Instant;

const A: &str = "device-a";

fn uid(n: i64) -> UserId {
    UserId::new(n).unwrap()
}

fn params(server: &FakeServer) -> ConnectParams {
    ConnectParams {
        profile: format!("fake/{A}"),
        token: SecretString::from(A),
        connector: Arc::new(MemConnector::new(server.clone())),
        history: server.history(),
        dms: server.dms(),
        assets: server.assets(),
        warm: None,
        search: server.search(),
        profile_source: server.profile(),
        privacy_source: server.privacy(),
        channels_source: server.channel_routes(),
        uploads: server.uploads(),
        config: SessionConfig::default(),
        clock: Arc::new(ManualClock::new(1_800_000_000_000)),
        identity_public_key: None,
        first_sign_in: false,
        leave_owed: false,
        account: None,
        server: None,
        media: None,
    }
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn connect(server: &FakeServer) -> (Client, ClientHandle, SessionId) {
    let (tx, rx) = output_channel();
    let engine = Arc::new(FakeVoiceEngine::new(tx));
    let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
    let h = client.handle();
    let sid = h.connect(params(server)).await.unwrap();
    let st = h.connection_state(sid).unwrap();
    until("connected", || {
        matches!(*st.borrow(), ConnectionState::Connected { .. })
    })
    .await;
    (client, h, sid)
}

/// Pumps the client's deltas into `view` until `done` holds.
async fn view_until(
    h: &ClientHandle,
    view: &mut DeltaView,
    what: &str,
    done: impl Fn(&DeltaView) -> bool,
) {
    let end = Instant::now() + Duration::from_secs(120);
    loop {
        let groups = h.deltas().take_all();
        view.apply_all(groups.iter());
        if done(view) {
            return;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Edge case 1: a member that joined, changed roles and renamed is shown
/// with all of it, and a ban removes the row and its presence.
#[tokio::test(start_paused = true)]
async fn member_frames_reach_the_view_in_order() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, _sid) = connect(&server).await;
    let mut view = DeltaView::default();

    server.broadcast(
        "member_join",
        json!({"user": {"id": 9, "username": "nina", "role": "member", "role_ids": [4]},
               "status": "online"}),
    );
    server.broadcast(
        "member_update",
        json!({"user_id": 9, "role": "moderator", "role_ids": [3, 4]}),
    );
    server.broadcast(
        "user_update",
        json!({"user_id": 9, "username": "nina", "avatar": null, "display_name": "Nina",
               "about": null, "banner": null, "banner_color": null}),
    );
    view_until(&h, &mut view, "renamed member", |v| {
        v.members.get(&uid(9)).is_some_and(|m| &*m.name == "Nina")
    })
    .await;
    let m = &view.members[&uid(9)];
    assert_eq!(&*m.top_role, "moderator");
    assert_eq!(m.role_ids.len(), 2);
    assert_eq!(view.presence[&uid(9)].status, UserStatus::Online);

    server.broadcast("member_ban", json!({"user_id": 9}));
    view_until(&h, &mut view, "ban", |v| !v.members.contains_key(&uid(9))).await;
    assert!(!view.presence.contains_key(&uid(9)));
    h.shutdown().await;
}

/// Edge case 2: a full resync whose `ready` no longer lists a member
/// replaces the list, so a member that joined before the drop is gone.
#[tokio::test(start_paused = true)]
async fn a_full_resync_replaces_the_member_list() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, _sid) = connect(&server).await;
    let mut view = DeltaView::default();
    server.broadcast(
        "member_join",
        json!({"user": {"id": 9, "username": "nina", "role": "member", "role_ids": [4]},
               "status": "online"}),
    );
    view_until(&h, &mut view, "join", |v| v.members.contains_key(&uid(9))).await;

    // The fake's ready lists no members.
    server.script(|s| s.force_full = true);
    server.cut_token(A);
    view_until(&h, &mut view, "snapshot", |v| v.members.is_empty()).await;
    assert!(view.presence.is_empty());
    h.shutdown().await;
}
