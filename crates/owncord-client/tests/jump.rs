//! Jump to a message end to end: the window shows the history around the
//! message, detached from the live tail, and the view gets the answer
//! after the rows. The session reaches the fake server in memory under
//! paused tokio time (G-120).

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
use owncord_core::{ConnectionState, DeltaView, HistoryEdge, JumpLanding, VisiblePanes, WindowKey};
use owncord_proto::{ChannelId, MessageId, SessionId};
use owncord_testserver::{FakeServer, MemConnector};
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;
use tokio::time::Instant;

const A: &str = "device-a";

fn w(n: i64) -> WindowKey {
    WindowKey(ChannelId::new(n).unwrap())
}

fn mid(n: i64) -> MessageId {
    MessageId::new(n).unwrap()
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
    let params = ConnectParams::over_connector(
        format!("fake/{A}"),
        Arc::new(MemConnector::new(server.clone())),
        server.history(),
        SecretString::from(A),
    );
    let sid = h.connect(params).await.unwrap();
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

fn ids(view: &DeltaView, window: WindowKey) -> Vec<i64> {
    view.windows
        .get(&window)
        .map(|rows| {
            rows.iter()
                .filter_map(|r| r.server_id())
                .map(MessageId::get)
                .collect()
        })
        .unwrap_or_default()
}

fn show(h: &ClientHandle, sid: SessionId, channel: i64) {
    h.navigate(VisiblePanes {
        session_id: Some(sid),
        main_channel: ChannelId::new(channel),
        ..VisiblePanes::default()
    });
}

/// Edge case 1: the jump is sent right with the navigation that opens the
/// window, before the session has opened it. The window opens on the
/// history around the message (not the newest page), detached; a live
/// message is held, not shown, until the reader goes back to the present.
#[tokio::test(start_paused = true)]
async fn a_jump_with_the_navigation_opens_the_window_around_the_message() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let posted: Vec<i64> = (0..400)
        .map(|i| server.post(1, 9, &format!("m{i}")))
        .collect();
    let target = posted[100];
    let (_client, h, sid) = connect(&server).await;
    let mut view = DeltaView::default();

    h.jump_to_message(sid, w(1), mid(target)).unwrap();
    show(&h, sid, 1);
    view_until(&h, &mut view, "the jump", |v| v.jumps.contains_key(&w(1))).await;
    assert_eq!(view.jumps[&w(1)], (mid(target), JumpLanding::Found));
    let rows = ids(&view, w(1));
    assert!(rows.contains(&target));
    assert_eq!(rows.first(), Some(&posted[50]));
    assert_eq!(rows.len(), 100);
    assert_eq!(view.history[&w(1)], (HistoryEdge::More, HistoryEdge::More));
    assert_eq!(server.arounds(), vec![(1, target)]);

    let live = server.post(1, 9, "while detached");
    tokio::time::sleep(Duration::from_millis(200)).await;
    view.apply_all(h.deltas().take_all().iter());
    assert!(!ids(&view, w(1)).contains(&live), "held while detached");

    h.jump_to_present(sid, w(1)).unwrap();
    view_until(&h, &mut view, "the present", |v| {
        ids(v, w(1)).last() == Some(&live)
    })
    .await;
    assert_eq!(view.history[&w(1)].1, HistoryEdge::End);
}

/// Edge case 2: the connection drops and the jump is sent while the
/// session reconnects. The reconnect's revalidation reads around the
/// message, and the answer comes once.
#[tokio::test(start_paused = true)]
async fn a_jump_while_offline_is_answered_after_the_reconnect() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let posted: Vec<i64> = (0..300)
        .map(|i| server.post(1, 9, &format!("m{i}")))
        .collect();
    let (_client, h, sid) = connect(&server).await;
    let mut view = DeltaView::default();
    show(&h, sid, 1);
    view_until(&h, &mut view, "newest page", |v| {
        ids(v, w(1)).last() == posted.last()
    })
    .await;

    let st = h.connection_state(sid).unwrap();
    server.cut_all();
    until("offline", || {
        !matches!(*st.borrow(), ConnectionState::Connected { .. })
    })
    .await;
    h.jump_to_message(sid, w(1), mid(posted[10])).unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(server.arounds().is_empty(), "offline, the jump waits");

    view_until(&h, &mut view, "the jump", |v| v.jumps.contains_key(&w(1))).await;
    assert_eq!(view.jumps[&w(1)], (mid(posted[10]), JumpLanding::Found));
    assert!(ids(&view, w(1)).contains(&posted[10]));
    assert_eq!(server.arounds(), vec![(1, posted[10])]);
}

/// A message the window holds is answered at once, without a read; a
/// message that is gone is answered as not found and the window shows its
/// newest page.
#[tokio::test(start_paused = true)]
async fn held_and_missing_messages() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let posted: Vec<i64> = (0..20)
        .map(|i| server.post(1, 9, &format!("m{i}")))
        .collect();
    let (_client, h, sid) = connect(&server).await;
    let mut view = DeltaView::default();
    show(&h, sid, 1);
    view_until(&h, &mut view, "newest page", |v| ids(v, w(1)).len() == 20).await;

    h.jump_to_message(sid, w(1), mid(posted[3])).unwrap();
    view_until(&h, &mut view, "the jump", |v| v.jumps.contains_key(&w(1))).await;
    assert_eq!(view.jumps[&w(1)], (mid(posted[3]), JumpLanding::Found));
    assert!(server.arounds().is_empty());

    server.delete(1, posted[5]);
    view_until(&h, &mut view, "the delete", |v| {
        !ids(v, w(1)).contains(&posted[5])
    })
    .await;
    h.jump_to_message(sid, w(1), mid(posted[5])).unwrap();
    view_until(&h, &mut view, "not found", |v| {
        v.jumps[&w(1)] == (mid(posted[5]), JumpLanding::Gone)
    })
    .await;
    assert_eq!(server.arounds(), vec![(1, posted[5])]);
    assert_eq!(view.history[&w(1)].1, HistoryEdge::End);
}

/// Sending from a jumped-to place shows the present with the sent message.
#[tokio::test(start_paused = true)]
async fn a_send_from_a_jumped_window_shows_the_present() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let posted: Vec<i64> = (0..400)
        .map(|i| server.post(1, 9, &format!("m{i}")))
        .collect();
    let (_client, h, sid) = connect(&server).await;
    let mut view = DeltaView::default();
    show(&h, sid, 1);
    h.jump_to_message(sid, w(1), mid(posted[100])).unwrap();
    view_until(&h, &mut view, "the jump", |v| v.jumps.contains_key(&w(1))).await;
    assert_eq!(view.history[&w(1)].1, HistoryEdge::More, "detached");
    let _sent = h
        .send_message(sid, ChannelId::new(1).unwrap(), "mine".to_owned())
        .unwrap();
    view_until(&h, &mut view, "the present with the sent message", |v| {
        v.history[&w(1)].1 == HistoryEdge::End
            && v.windows[&w(1)]
                .last()
                .is_some_and(|r| r.content.as_ref() == "mine")
    })
    .await;
    assert_eq!(server.arounds(), vec![(1, posted[100])], "read around once");
}
