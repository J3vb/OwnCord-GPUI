//! Direct messages through a session against the fake server: the list from
//! `ready`, live DM messages, opening and closing a DM over REST, and a full
//! `ready` after a reconnect.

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

use owncord_core::{
    ConnectionState, DeltaView, ServerSession, SessionConfig, SessionHandle, SessionParams,
    SharedAccumulator, VisiblePanes,
};
use owncord_proto::{ChannelId, SessionId, UserId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use secrecy::SecretString;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const TOKEN: &str = "device-a";
const ME: i64 = 7;

fn c(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

struct Harness {
    session: Option<ServerSession>,
    handle: SessionHandle,
    acc: Arc<SharedAccumulator>,
    view: DeltaView,
    panes: watch::Sender<VisiblePanes>,
    _voice: mpsc::Receiver<owncord_core::VoiceSignal>,
}

impl Harness {
    fn new(server: &FakeServer) -> Self {
        let sid = SessionId::new(1).unwrap();
        let acc = Arc::new(SharedAccumulator::new(|| {}));
        let (voice_tx, voice) = mpsc::channel(16);
        let (panes, panes_rx) = watch::channel(VisiblePanes {
            session_id: Some(sid),
            main_channel: Some(c(1)),
            window_focused: true,
            main_at_bottom: true,
            ..VisiblePanes::default()
        });
        let session = ServerSession::spawn(SessionParams {
            session_id: sid,
            token: SecretString::from(TOKEN),
            identity_public_key: None,
            config: SessionConfig::default(),
            connector: Arc::new(MemConnector::new(server.clone())),
            history: server.history(),
            dms: server.dms(),
            assets: server.assets(),
            profile_source: server.profile(),
            privacy_source: server.privacy(),
            channels_source: server.channel_routes(),
            warm: None,
            unsent: None,
            clock: Arc::new(ManualClock::new(1_800_000_000_000)),
            sink: acc.clone(),
            alerts: None,
            voice: voice_tx,
            panes: panes_rx,
            first_sign_in: false,
            leave_owed: false,
            rng_seed: Some(42),
            parent: CancellationToken::new(),
        });
        Self {
            handle: session.handle(),
            session: Some(session),
            acc,
            view: DeltaView::default(),
            panes,
            _voice: voice,
        }
    }

    fn pump(&mut self) {
        let groups = self.acc.take_all();
        self.view.apply_all(groups.iter());
    }

    fn dm_ids(&mut self) -> Vec<i64> {
        self.pump();
        self.view.dms.iter().map(|r| r.id.get()).collect()
    }

    fn unread(&mut self, channel: i64) -> Option<u32> {
        self.pump();
        self.view.unread.get(&c(channel)).map(|u| u.unread)
    }

    async fn until(&mut self, what: &str, mut f: impl FnMut(&mut Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(120);
        while !f(self) {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn connected(&mut self) {
        self.until("connected", |h| {
            matches!(
                *h.handle.state().borrow(),
                ConnectionState::Connected { .. }
            )
        })
        .await;
    }

    async fn finish(mut self) {
        let s = self.session.take().unwrap();
        let _ = s.finish(Duration::from_secs(2)).await;
    }
}

#[tokio::test(start_paused = true)]
async fn ready_lists_open_dms_and_a_dm_message_moves_its_dm_up_and_counts() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let second = server.add_dm(21, 0);
    let first = server.add_dm(20, 2);
    let mut h = Harness::new(&server);
    h.connected().await;
    // No messages yet: the one opened last is first.
    h.until("both DMs", |h| h.dm_ids() == vec![first, second])
        .await;
    assert_eq!(h.unread(first), Some(2));
    assert_eq!(h.unread(second), Some(0));

    // Not focused, yet it arrives: DM events reach participants.
    server.post_dm(second, 21, "hi there");
    h.until("second on top", |h| h.dm_ids() == vec![second, first])
        .await;
    assert_eq!(h.view.dms[0].preview.text(), "hi there");
    assert_eq!(h.unread(second), Some(1));
    h.finish().await;
}

/// Opening a DM sends the caller no frame; the answer comes only once the
/// list holds the DM, so the UI can show it at once. Closing it removes the
/// DM and its counters when the server confirms.
#[tokio::test(start_paused = true)]
async fn opening_a_dm_answers_once_the_list_holds_it_and_closing_removes_it() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let mut h = Harness::new(&server);
    h.connected().await;

    let rx = h.handle.open_dm(UserId::new(30).unwrap()).unwrap();
    let dm = rx.await.unwrap().unwrap();
    assert_eq!(h.dm_ids(), vec![dm.get()]);
    assert_eq!(h.view.dms[0].peers[0].id.get(), 30);
    assert_eq!(h.unread(dm.get()), Some(0));

    // Opening it again finds the same DM.
    let again = h.handle.open_dm(UserId::new(30).unwrap()).unwrap();
    assert_eq!(again.await.unwrap().unwrap(), dm);

    let closed = h.handle.close_dm(dm).unwrap();
    closed.await.unwrap().unwrap();
    h.until("DM gone", |h| h.dm_ids().is_empty()).await;
    assert_eq!(h.unread(dm.get()), None);
    h.finish().await;
}

/// A list read that fails after the open is tried again; one that keeps
/// failing answers with the error instead of a DM the views cannot show.
#[tokio::test(start_paused = true)]
async fn a_failed_list_read_after_an_open_is_retried_or_reported() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let mut h = Harness::new(&server);
    h.connected().await;

    server.fail_dm_list(2);
    let dm = h.handle.open_dm(UserId::new(30).unwrap()).unwrap();
    let dm = dm.await.unwrap().unwrap();
    assert_eq!(h.dm_ids(), vec![dm.get()]);
    assert_eq!(h.unread(dm.get()), Some(0));

    server.fail_dm_list(10);
    let failed = h.handle.open_dm(UserId::new(31).unwrap()).unwrap();
    assert!(failed.await.unwrap().is_err());
    assert_eq!(h.dm_ids(), vec![dm.get()]);
    h.finish().await;
}

/// A DM closed on another device while this one was away is gone after the
/// full `ready` of the reconnect, with its counters.
#[tokio::test(start_paused = true)]
async fn a_full_ready_after_a_reconnect_drops_a_dm_closed_meanwhile() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let kept = server.add_dm(20, 1);
    let gone = server.add_dm(21, 3);
    let mut h = Harness::new(&server);
    h.connected().await;
    h.until("both DMs", |h| h.dm_ids().len() == 2).await;

    server.drop_dm(gone);
    server.script(|s| s.force_full = true);
    server.cut_all();
    h.until("closed DM dropped", |h| h.dm_ids() == vec![kept])
        .await;
    assert_eq!(h.unread(gone), None);
    assert_eq!(h.unread(kept), Some(1));
    h.finish().await;
}

/// The DM popup is read while it is open at the bottom of a focused
/// window: its badge clears; scrolled up, a new message counts again.
#[tokio::test(start_paused = true)]
async fn the_dm_popup_at_the_bottom_reads_its_dm() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let dm = server.add_dm(30, 2);
    server.post_dm(dm, 30, "one");
    server.post_dm(dm, 30, "two");
    let mut h = Harness::new(&server);
    h.connected().await;
    h.until("DM counted", |h| h.unread(dm) == Some(2)).await;

    let base = *h.panes.borrow();
    h.panes.send_replace(VisiblePanes {
        open_dm: Some(c(dm)),
        dm_at_bottom: true,
        ..base
    });
    h.until("DM read", |h| h.unread(dm) == Some(0)).await;

    h.panes.send_replace(VisiblePanes {
        open_dm: Some(c(dm)),
        dm_at_bottom: false,
        ..base
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    server.post_dm(dm, 30, "three");
    h.until("new DM message counted", |h| h.unread(dm) == Some(1))
        .await;
    h.finish().await;
}

/// Edge case: switching to another server stops reading this one's DM
/// popup, so a DM that arrives meanwhile counts.
#[tokio::test(start_paused = true)]
async fn another_server_on_screen_stops_reading_the_popup() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let dm = server.add_dm(30, 1);
    server.post_dm(dm, 30, "first");
    let mut h = Harness::new(&server);
    h.connected().await;
    h.until("DM counted", |h| h.unread(dm) == Some(1)).await;
    let base = *h.panes.borrow();
    h.panes.send_replace(VisiblePanes {
        open_dm: Some(c(dm)),
        dm_at_bottom: true,
        ..base
    });
    h.until("DM read", |h| h.unread(dm) == Some(0)).await;

    h.panes.send_replace(VisiblePanes {
        session_id: Some(SessionId::new(2).unwrap()),
        main_channel: Some(c(1)),
        ..VisiblePanes::default()
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    server.post_dm(dm, 30, "second");
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.until("DM counted on the other server", |h| {
        h.unread(dm) == Some(1)
    })
    .await;
    h.finish().await;
}
