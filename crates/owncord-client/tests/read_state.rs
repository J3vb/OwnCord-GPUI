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
use owncord_core::{ConnectionState, DeltaView, SessionConfig, VisiblePanes, WindowKey};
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
    let marks = server.client_frames("mark_read");
    let marks: Vec<_> = marks.iter().map(|f| &f["payload"]).collect();
    assert_eq!(marks, [&json!({"channel_id": 2, "message_id": id})]);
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
    let marks = server.client_frames("mark_read");
    let marks: Vec<_> = marks.iter().map(|f| &f["payload"]).collect();
    assert_eq!(marks, [&json!({"channel_id": 2, "message_id": id})]);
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
    let marks = server.client_frames("mark_read");
    let marks: Vec<_> = marks.iter().map(|f| &f["payload"]).collect();
    assert_eq!(marks, [&json!({"channel_id": dm, "message_id": id})]);
    h.shutdown().await;
}

/// Edge case 2: a `read_state` from another device replaces a channel's
/// counters, and the channel being read ignores a `mention_count`.
#[tokio::test(start_paused = true)]
async fn read_state_replaces_and_the_read_channel_ignores_mention_totals() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let shown = server.post(1, 9, "hello");
    let (_client, h, sid) = connect(&server).await;
    let mut view = DeltaView::default();
    h.navigate(VisiblePanes {
        session_id: Some(sid),
        main_channel: Some(cid(1)),
        window_focused: true,
        main_at_bottom: true,
        ..VisiblePanes::default()
    });
    // Until its rows are there, what comes for the channel counts.
    view_until(&h, &mut view, "the read channel", |v| {
        let read = v.unread.get(&cid(1));
        read.is_some_and(|r| r.last_read == MessageId::new(shown)) && v.unread.contains_key(&cid(2))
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

/// Reading part of a channel's unread messages marks that part, and the
/// server's answer sets the count left.
#[tokio::test(start_paused = true)]
async fn seeing_part_of_the_unread_messages_marks_that_part() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, sid) = connect(&server).await;
    let mut view = DeltaView::default();
    server.broadcast(
        "read_state",
        json!({"channel_id": 2, "last_read_message_id": 40, "unread_count": 5,
               "mention_count": 0}),
    );
    view_until(&h, &mut view, "unread", |v| {
        v.unread.get(&cid(2)).is_some_and(|r| r.unread == 5)
    })
    .await;
    h.mark_seen(sid, cid(2), MessageId::new(43).unwrap())
        .unwrap();
    until("mark_read", || {
        !server.client_frames("mark_read").is_empty()
    })
    .await;
    let marks = server.client_frames("mark_read");
    assert_eq!(marks.len(), 1);
    assert_eq!(
        marks[0]["payload"],
        json!({"channel_id": 2, "message_id": 43})
    );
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
                "last_message_at": null, "created_at": "2026-12-19 00:00:00"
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

/// While another server is on screen this one holds no messages, but what
/// arrives still counts; shown again, it sends the open channel whole.
#[tokio::test(start_paused = true)]
async fn a_server_that_is_not_shown_counts_and_comes_back_whole() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    server.post(1, 9, "first");
    let (_client, h, sid) = connect(&server).await;
    let panes = |session, visit| VisiblePanes {
        session_id: SessionId::new(session),
        visit,
        main_channel: Some(cid(1)),
        window_focused: true,
        main_at_bottom: true,
        ..VisiblePanes::default()
    };
    let rows = |v: &DeltaView| {
        let window = v.windows.get(&WindowKey(cid(1)));
        window.map_or(0, Vec::len)
    };
    let mut view = DeltaView::default();
    h.navigate(panes(sid.get(), 1));
    view_until(&h, &mut view, "the channel", |v| rows(v) == 1).await;

    h.navigate(panes(sid.get() + 1, 2));
    tokio::time::sleep(Duration::from_millis(50)).await;
    // What the app does when it shows another server.
    view.windows.clear();
    server.post(1, 9, "second");
    view_until(&h, &mut view, "the badge", |v| {
        v.unread.get(&cid(1)).is_some_and(|u| u.unread == 1)
    })
    .await;
    assert!(rows(&view) <= 1, "nothing older is kept or sent");

    h.navigate(panes(sid.get(), 3));
    view_until(&h, &mut view, "both messages", |v| rows(v) == 2).await;
    h.shutdown().await;
}

/// Marking the server as read clears every channel's badge at once and tells
/// the server; a channel with nothing new is left alone.
#[tokio::test(start_paused = true)]
async fn marking_the_server_as_read_clears_every_channel() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, sid) = connect(&server).await;
    let mut view = DeltaView::default();
    view_until(&h, &mut view, "ready counters", |v| {
        v.unread.contains_key(&cid(2))
    })
    .await;
    let id = server.post(2, 9, "hi @me");
    server.broadcast("mention_count", json!({"channel_id": 2, "count": 1}));
    server.broadcast(
        "channel_activity",
        json!({"channels": [{"channel_id": 2, "message_id": id, "author_id": 9,
                             "mentions_you": true, "mentions_everyone": false}]}),
    );
    view_until(&h, &mut view, "badge", |v| {
        v.unread[&cid(2)].unread == 1 && v.unread[&cid(2)].mentions == 1
    })
    .await;
    h.mark_server_read(sid).unwrap();
    view_until(&h, &mut view, "cleared", |v| {
        v.unread[&cid(2)].unread == 0 && v.unread[&cid(2)].mentions == 0
    })
    .await;
    until("mark_read", || {
        !server.client_frames("mark_read").is_empty()
    })
    .await;
    let marks = server.client_frames("mark_read");
    assert_eq!(marks.len(), 1, "{marks:?}");
    assert_eq!(
        marks[0]["payload"],
        json!({"channel_id": 2, "message_id": id})
    );
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn a_message_deleted_before_it_was_read_leaves_no_badge() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, sid) = connect(&server).await;
    let mut view = DeltaView::default();
    view_until(&h, &mut view, "ready counters", |v| {
        v.unread.contains_key(&cid(2))
    })
    .await;
    let id = server.post(2, 9, "gone soon");
    server.broadcast(
        "channel_activity",
        json!({"channels": [{"channel_id": 2, "message_id": id, "author_id": 9,
                             "mentions_you": false, "mentions_everyone": false}]}),
    );
    view_until(&h, &mut view, "badge", |v| v.unread[&cid(2)].unread == 1).await;
    server.delete(2, id);

    h.navigate(VisiblePanes {
        session_id: Some(sid),
        main_channel: Some(cid(2)),
        window_focused: true,
        main_at_bottom: true,
        ..VisiblePanes::default()
    });
    view_until(&h, &mut view, "cleared", |v| v.unread[&cid(2)].unread == 0).await;
    h.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn a_dm_popup_opened_while_offline_is_read_after_the_resume() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let dm = server.add_dm(9, 0);
    let connector = Arc::new(MemConnector::new(server.clone()));
    let (tx, rx) = output_channel();
    let engine = Arc::new(FakeVoiceEngine::new(tx));
    let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
    let h = client.handle();
    let mut with = params(&server);
    with.connector = connector.clone();
    let sid = h.connect(with).await.unwrap();
    let st = h.connection_state(sid).unwrap();
    until("connected", || {
        matches!(*st.borrow(), ConnectionState::Connected { .. })
    })
    .await;
    let mut view = DeltaView::default();
    let popup = VisiblePanes {
        session_id: Some(sid),
        open_dm: Some(cid(dm)),
        window_focused: true,
        dm_at_bottom: true,
        ..VisiblePanes::default()
    };
    let closed = VisiblePanes {
        open_dm: None,
        ..popup
    };
    let fresh = |v: &DeltaView| v.stale.get(&WindowKey(cid(dm))) == Some(&false);
    h.navigate(popup);
    view_until(&h, &mut view, "loaded", fresh).await;
    // A sequenced frame, so that the server resumes by replay.
    server.post_dm(dm, 9, "hi");
    view_until(&h, &mut view, "first", |v| {
        v.windows[&WindowKey(cid(dm))].len() == 1
    })
    .await;
    h.navigate(closed);
    view_until(&h, &mut view, "stale", |v| !fresh(v)).await;

    connector.fail_next_dials(3);
    server.cut_all();
    until("offline", || {
        !matches!(*st.borrow(), ConnectionState::Connected { .. })
    })
    .await;
    h.navigate(popup);
    let id = server.post_dm(dm, 9, "are you there");
    until("resumed", || server.auth_count() == 2).await;
    view_until(&h, &mut view, "read", |v| {
        fresh(v)
            && v.unread
                .get(&cid(dm))
                .is_some_and(|u| u.unread == 0 && u.last_read == MessageId::new(id))
    })
    .await;
    h.shutdown().await;
}

/// A message posted as the channel opens, which the client hears of in no
/// frame, is there after the channel's second read.
#[tokio::test(start_paused = true)]
async fn a_message_missed_as_the_channel_opens_is_read_again() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    server.post(1, 9, "first");
    let (_client, h, sid) = connect(&server).await;
    let rows = |v: &DeltaView| v.windows.get(&WindowKey(cid(1))).map_or(0, Vec::len);
    let mut view = DeltaView::default();
    h.navigate(VisiblePanes {
        session_id: Some(sid),
        main_channel: Some(cid(1)),
        window_focused: true,
        main_at_bottom: true,
        ..VisiblePanes::default()
    });
    view_until(&h, &mut view, "the channel", |v| rows(v) == 1).await;

    server.post_unheard(1, 9, "missed");
    view_until(&h, &mut view, "both messages", |v| rows(v) == 2).await;
    h.shutdown().await;
}
