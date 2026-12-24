//! What a panic in the session costs (architecture section 6.4): one in a
//! frame a new connection with the full state, one elsewhere the session.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

mod common;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_core::{
    ConnectionState, DeltaGroup, DeltaKind, DeltaSink, PushOutcome, SessionParams,
    SharedAccumulator, TerminalReason, WindowKey,
};
use owncord_proto::PROTOCOL_EPOCH;
use owncord_testserver::{FakeServer, MemConnector};
use serde_json::json;
use tokio::time::{Instant, sleep};

use common::{Harness, TOKEN, ch, panes, server};

/// When the changes for the screen panic, instead of reaching it.
#[derive(Clone, Copy)]
enum Boom {
    Never,
    /// The next ones with one of these do.
    Once(fn(&DeltaKind) -> bool),
    /// All with one of these do.
    Always(fn(&DeltaKind) -> bool),
}

struct Screen {
    told: SharedAccumulator,
    boom: Mutex<Boom>,
}

impl DeltaSink for Screen {
    fn push(&self, group: DeltaGroup) -> PushOutcome {
        let mut boom = self.boom.lock().unwrap();
        let has = |of: fn(&DeltaKind) -> bool| group.deltas.iter().any(|d| of(&d.kind));
        let now = match *boom {
            Boom::Never => false,
            Boom::Once(of) if has(of) => {
                *boom = Boom::Never;
                true
            }
            Boom::Once(_) => false,
            Boom::Always(of) => has(of),
        };
        drop(boom);
        assert!(!now, "boom");
        self.told.push(group)
    }
}

impl Screen {
    fn boom(&self, when: Boom) {
        *self.boom.lock().unwrap() = when;
    }

    fn went_off(&self) -> bool {
        matches!(*self.boom.lock().unwrap(), Boom::Never)
    }
}

fn anything(_: &DeltaKind) -> bool {
    true
}

/// A session whose changes go to a [`Screen`].
fn spawn(server: FakeServer) -> (Harness, Arc<Screen>) {
    spawn_with(server, |_| {})
}

fn spawn_with(server: FakeServer, edit: impl FnOnce(&mut SessionParams)) -> (Harness, Arc<Screen>) {
    let screen = Arc::new(Screen {
        told: SharedAccumulator::new(|| {}),
        boom: Mutex::new(Boom::Never),
    });
    let h = Harness::spawn(server, panes(), 64, |p| {
        p.sink = screen.clone();
        edit(p);
    });
    (h, screen)
}

/// Runs the session until what the screen shows fits `f`.
async fn shows(h: &mut Harness, screen: &Screen, what: &str, f: impl Fn(&Harness) -> bool) {
    let limit = Duration::from_secs(120);
    h.wait(what, limit, |h| {
        h.view.apply_all(screen.told.take_all().iter());
        f(h)
    })
    .await;
}

/// It is connected again, on connection number `n`, and has shown what it
/// was told there.
async fn settled(h: &mut Harness, screen: &Screen, n: usize) {
    shows(h, screen, "the next connection", |h| {
        h.is_connected() && h.server.client_frames_of(TOKEN, "auth").len() == n
    })
    .await;
    assert!(screen.went_off(), "nothing panicked");
    sleep(Duration::from_secs(1)).await;
    shows(h, screen, "what it was told", |_| true).await;
}

fn message(id: i64, author: i64) -> serde_json::Value {
    json!({"id": id, "channel_id": 1, "user": {"id": author, "username": "u"},
        "content": "x", "timestamp": "2027-01-15 08:00:00"})
}

/// The change that frame made is told then, although the state already had
/// it.
#[tokio::test(start_paused = true)]
async fn a_panic_in_one_frame_is_followed_by_a_resync() {
    let (mut h, screen) = spawn(server());
    shows(&mut h, &screen, "the tree", |h| !h.view.channels.is_empty()).await;
    screen.boom(Boom::Once(anything));
    let renamed = json!({"id": 2, "name": "renamed", "type": "text", "position": 1,
        "category": "", "topic": ""});
    h.server.patch_channel(2, &json!({"name": "renamed"}));
    h.server.broadcast("channel_update", renamed);
    settled(&mut h, &screen, 2).await;
    assert!(h.view.channels.iter().any(|c| &*c.name == "renamed"));
    let auths = h.server.client_frames("auth");
    assert_eq!(auths[1]["payload"]["full_state"], true, "not a resume");
    let failures = &h.handle.counters().decode_failures;
    assert_eq!(failures.load(Ordering::SeqCst), 1);
    h.server.broadcast("chat_message", message(101, 2));
    shows(&mut h, &screen, "a later message", |h| {
        h.view.server_ids(WindowKey(ch(1))).contains(&101)
    })
    .await;
    h.finish().await;
}

/// What the frame took out of the state is taken off the screen as well: no
/// later frame would name it.
#[tokio::test(start_paused = true)]
async fn what_the_frame_removed_does_not_stay_on_the_screen() {
    let server = server();
    let dm = server.add_dm(2, 3);
    let (mut h, screen) = spawn(server);
    shows(&mut h, &screen, "the DM", |h| {
        h.view.unread.get(&ch(dm)).is_some_and(|u| u.unread == 3)
    })
    .await;

    // A DM that closed.
    screen.boom(Boom::Once(|d| {
        matches!(d, DeltaKind::ChannelRemoved { .. })
    }));
    h.server.drop_dm(dm);
    let closed = json!({"channel_id": dm});
    h.server.broadcast("dm_channel_close", closed);
    settled(&mut h, &screen, 2).await;
    assert!(h.view.dms.is_empty());
    assert_eq!(h.view.unread.get(&ch(dm)), None);

    // Somebody who stopped typing by sending.
    let typing = json!({"channel_id": 1, "user_id": 2, "username": "u"});
    h.server.broadcast("typing", typing);
    let typists = |h: &Harness| h.view.typing.get(&ch(1)).map_or(0, |t| t.len());
    shows(&mut h, &screen, "typing", |h| typists(h) == 1).await;
    screen.boom(Boom::Once(anything));
    h.server.broadcast("chat_message", message(101, 2));
    settled(&mut h, &screen, 3).await;
    assert_eq!(typists(&h), 0);
    h.finish().await;
}

/// Calls are kept beside the rest of the state.
#[tokio::test(start_paused = true)]
async fn a_ring_that_ended_in_the_frame_does_not_go_on() {
    let server = server();
    server.add_account("alice", 2, "alice");
    let alice = server.virtual_device("alice");
    alice.send("auth", json!({"token": "alice", "epoch": PROTOCOL_EPOCH}));
    let dm = server.add_dm(2, 0);
    let (mut h, screen) = spawn(server);
    shows(&mut h, &screen, "the DM", |h| h.view.dms.len() == 1).await;
    alice.send("voice_join", json!({"channel_id": dm}));
    alice.send("call_ring", json!({"channel_id": dm}));
    let rings = |h: &Harness| h.view.calls.incoming.is_some();
    shows(&mut h, &screen, "a ring", rings).await;
    let calls = |d: &DeltaKind| matches!(d, DeltaKind::CallsChanged { .. });
    screen.boom(Boom::Once(calls));
    alice.send("voice_leave", json!({}));
    settled(&mut h, &screen, 2).await;
    assert!(!rings(&h));
    h.finish().await;
}

/// Edge case: a `ready` that panics each time is told to the user, and tried
/// again at the pace of a server that is down. It never counts as read: the
/// server would end a running call.
#[tokio::test(start_paused = true)]
async fn a_ready_that_always_panics_is_unreadable_and_not_connected() {
    let (mut h, screen) = spawn(server());
    shows(&mut h, &screen, "the tree", |h| !h.view.channels.is_empty()).await;
    for id in [101, 102] {
        h.server.broadcast("chat_message", message(id, 2));
    }
    shows(&mut h, &screen, "messages", |h| {
        h.view.server_ids(WindowKey(ch(1))).contains(&102)
    })
    .await;

    // Followed as the app does: a state shown for a moment counts.
    let mut states = h.handle.state();
    let blinked = tokio::spawn(async move {
        let mut away = false;
        while states.changed().await.is_ok() {
            match &*states.borrow_and_update() {
                ConnectionState::Unreadable { .. } => away = true,
                ConnectionState::Connected { .. } if away => return true,
                _ => {}
            }
        }
        false
    });
    let ready = |d: &DeltaKind| matches!(d, DeltaKind::ChannelTreeChanged { .. });
    screen.boom(Boom::Always(ready));
    h.server.patch_channel(2, &json!({"name": "renamed"}));
    h.server.restart_process(50);
    sleep(Duration::from_secs(600)).await;
    assert!(!blinked.is_finished(), "it said connected in between");
    let auths = h.server.client_frames("auth");
    assert!((10..60).contains(&auths.len()), "{} tries", auths.len());
    for auth in &auths[1..] {
        assert_ne!(auth["payload"]["last_seq"], 0, "{auth}");
    }
    screen.boom(Boom::Never);
    settled(&mut h, &screen, auths.len() + 1).await;
    assert!(blinked.await.unwrap());
    h.finish().await;
}

/// Edge case: a panic after a good while does not wait as long as the last
/// time the server was down.
#[tokio::test(start_paused = true)]
async fn a_panic_after_a_good_while_waits_only_shortly() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    conn.fail_next_dials(8);
    let (mut h, screen) = spawn_with(server, |p| p.connector = Arc::new(conn));
    shows(&mut h, &screen, "connected", |h| h.is_connected()).await;
    sleep(Duration::from_secs(600)).await;
    screen.boom(Boom::Once(anything));
    h.server.broadcast("chat_message", message(101, 2));
    let panicked = Instant::now();
    let auths = |h: &mut Harness| h.server.client_frames("auth").len() == 2;
    h.wait("the next one", Duration::from_secs(60), auths).await;
    let waited = panicked.elapsed();
    assert!(waited < Duration::from_secs(3), "{waited:?}");
    h.finish().await;
}

/// Edge case: a panic anywhere else ends the session, and it says so.
#[tokio::test(start_paused = true)]
async fn a_session_that_panicked_says_it_failed() {
    let (mut h, screen) = spawn(server());
    shows(&mut h, &screen, "the tree", |h| !h.view.channels.is_empty()).await;
    screen.boom(Boom::Once(anything));
    h.handle.send_message(ch(1), "hello".into()).unwrap();
    let failed =
        |h: &mut Harness| matches!(h.state(), ConnectionState::Terminal(TerminalReason::Failed));
    h.wait("failed", Duration::from_secs(120), failed).await;
    h.finish().await;
}
