//! Read state end to end: unread hints and mention totals reach the view,
//! and reading a channel clears its badge and sends one `mark_read`. The
//! session reaches the fake server in memory under paused tokio time
//! (G-120).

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
use owncord_core::{ConnectionState, DeltaView, SessionConfig, VisiblePanes};
use owncord_proto::{ChannelId, MessageId, SessionId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;
use serde_json::json;
use tokio::time::Instant;

const A: &str = "device-a";

fn cid(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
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

/// Edge case 1: hints for a channel off screen count, and reading it clears
/// the badge and marks it read up to the newest message, once its window
/// has loaded and shows that message.
#[tokio::test(start_paused = true)]
async fn reading_a_hinted_channel_clears_it_and_marks_it_read() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, sid) = connect(&server).await;
    let mut view = DeltaView::default();
    view_until(&h, &mut view, "ready counters", |v| {
        v.unread.contains_key(&cid(2))
    })
    .await;

    // Not subscribed to channel 2: the message reaches this client as a hint.
    let id = server.post(2, 9, "hi @me");
    server.broadcast("mention_count", json!({"channel_id": 2, "count": 3}));
    server.broadcast(
        "channel_activity",
        json!({"channels": [{"channel_id": 2, "message_id": id, "author_id": 9,
                             "mentions_you": true, "mentions_everyone": false}]}),
    );
    view_until(&h, &mut view, "badge", |v| {
        v.unread[&cid(2)].unread == 1 && v.unread[&cid(2)].mentions == 3
    })
    .await;

    h.navigate(VisiblePanes {
        session_id: Some(sid),
        main_channel: Some(cid(2)),
        window_focused: true,
        main_at_bottom: true,
        ..VisiblePanes::default()
    });
    view_until(&h, &mut view, "cleared", |v| {
        v.unread[&cid(2)].unread == 0 && v.unread[&cid(2)].mentions == 0
    })
    .await;
    until("mark_read", || {
        !server.client_frames("mark_read").is_empty()
    })
    .await;
    assert_eq!(
        server.client_frames("mark_read"),
        vec![json!({"type": "mark_read", "payload": {"channel_id": 2, "message_id": id}})]
    );
    assert_eq!(view.unread[&cid(2)].last_read, MessageId::new(id));
    h.shutdown().await;
}

/// Mark as Read clears the badge and marks the channel up to its newest
/// message without looking at it.
#[tokio::test(start_paused = true)]
async fn a_channel_is_marked_read_from_its_menu() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, sid) = connect(&server).await;
    let mut view = DeltaView::default();
    view_until(&h, &mut view, "ready counters", |v| {
        v.unread.contains_key(&cid(2))
    })
    .await;
    let id = server.post(2, 9, "hi");
    server.broadcast(
        "channel_activity",
        json!({"channels": [{"channel_id": 2, "message_id": id, "author_id": 9,
                             "mentions_you": false, "mentions_everyone": false}]}),
    );
    view_until(&h, &mut view, "badge", |v| v.unread[&cid(2)].unread == 1).await;
    h.mark_read(sid, vec![cid(1), cid(2)]).unwrap();
    view_until(&h, &mut view, "cleared", |v| v.unread[&cid(2)].unread == 0).await;
    until("mark_read", || {
        !server.client_frames("mark_read").is_empty()
    })
    .await;
    assert_eq!(
        server.client_frames("mark_read"),
        vec![json!({"type": "mark_read", "payload": {"channel_id": 2, "message_id": id}})]
    );
    h.shutdown().await;
}

/// Mark as Read while offline: the badge stays away when the new `ready`
/// still counts the messages, and the mark goes out after it.
#[tokio::test(start_paused = true)]
async fn a_channel_marked_read_offline_stays_read_through_the_next_ready() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let dm = server.add_dm(9, 5);
    let id = server.post_dm(dm, 9, "hi");
    let (_client, h, sid) = connect(&server).await;
    let mut view = DeltaView::default();
    view_until(&h, &mut view, "badge", |v| {
        v.unread.get(&cid(dm)).is_some_and(|u| u.unread == 5)
    })
    .await;

    server.script(|s| s.force_full = true);
    server.cut_all();
    let st = h.connection_state(sid).unwrap();
    until("offline", || {
        !matches!(*st.borrow(), ConnectionState::Connected { .. })
    })
    .await;
    h.mark_read(sid, vec![cid(dm)]).unwrap();
    view_until(&h, &mut view, "cleared", |v| v.unread[&cid(dm)].unread == 0).await;
    assert!(server.client_frames("mark_read").is_empty());

    until("mark_read", || {
        !server.client_frames("mark_read").is_empty()
    })
    .await;
    assert_eq!(server.auth_count(), 2);
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        view.apply_all(h.deltas().take_all().iter());
        assert_eq!(view.unread[&cid(dm)].unread, 0);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(
        server.client_frames("mark_read"),
        vec![json!({"type": "mark_read", "payload": {"channel_id": dm, "message_id": id}})]
    );
    h.shutdown().await;
}

/// Edge case 2: a `read_state` from another device replaces a channel's
/// counters, and the channel being read ignores a `mention_count`.
#[tokio::test(start_paused = true)]
async fn read_state_replaces_and_the_read_channel_ignores_mention_totals() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, sid) = connect(&server).await;
    let mut view = DeltaView::default();
    h.navigate(VisiblePanes {
        session_id: Some(sid),
        main_channel: Some(cid(1)),
        window_focused: true,
        main_at_bottom: true,
        ..VisiblePanes::default()
    });
    view_until(&h, &mut view, "ready counters", |v| {
        v.unread.contains_key(&cid(2))
    })
    .await;
    server.broadcast("mention_count", json!({"channel_id": 1, "count": 4}));
    server.broadcast(
        "read_state",
        json!({"channel_id": 2, "last_read_message_id": 40, "unread_count": 5,
               "mention_count": 2}),
    );
    view_until(&h, &mut view, "read_state", |v| {
        v.unread[&cid(2)].unread == 5
    })
    .await;
    assert_eq!(view.unread[&cid(2)].mentions, 2);
    assert_eq!(view.unread[&cid(2)].last_read, MessageId::new(40));
    assert_eq!(view.unread[&cid(1)].mentions, 0);
    h.shutdown().await;
}

/// A followed thread counts the replies it is not open for; opening it at
/// the bottom reads it, and unfollowing it drops its counters.
#[tokio::test(start_paused = true)]
async fn a_followed_thread_counts_and_is_read_when_open() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, sid) = connect(&server).await;
    let mut view = DeltaView::default();
    view_until(&h, &mut view, "ready counters", |v| {
        v.unread.contains_key(&cid(1))
    })
    .await;
    let follow = |following: bool| {
        let mut p = json!({"thread_id": 50, "following": following});
        if following {
            p["thread"] = json!({
                "id": 50, "parent_id": 1, "name": "t", "owner_id": 9,
                "starter_message_id": null, "archived": false, "locked": false,
                "auto_archive_minutes": 1440, "message_count": 1,
                "last_message_at": null, "created_at": "2026-12-19T00:00:00Z"
            });
        }
        server.broadcast("thread_follow_update", p);
    };
    follow(true);
    let id = server.post(50, 9, "a reply");
    server.broadcast(
        "channel_activity",
        json!({"channels": [{"channel_id": 50, "message_id": id, "author_id": 9,
                             "mentions_you": false, "mentions_everyone": false}]}),
    );
    view_until(&h, &mut view, "badge", |v| {
        v.unread.get(&cid(50)).is_some_and(|u| u.unread == 1)
    })
    .await;

    h.navigate(VisiblePanes {
        session_id: Some(sid),
        main_channel: Some(cid(1)),
        thread: Some(cid(50)),
        window_focused: true,
        thread_at_bottom: true,
        ..VisiblePanes::default()
    });
    view_until(&h, &mut view, "read", |v| v.unread[&cid(50)].unread == 0).await;
    until("mark_read", || {
        server
            .client_frames("mark_read")
            .iter()
            .any(|f| f["payload"] == json!({"channel_id": 50, "message_id": id}))
    })
    .await;
    follow(false);
    view_until(&h, &mut view, "dropped", |v| {
        v.unread[&cid(50)].last_read.is_none()
    })
    .await;
    h.shutdown().await;
}
