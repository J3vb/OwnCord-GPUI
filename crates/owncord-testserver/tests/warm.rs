//! Warm start (D-194): the session shows its seed before the first
//! `ready`, `ready` replaces it, and the session saves a fresh warm start
//! at most every 30 s once connected and once more when it ends.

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

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_core::connection::BoxFuture;
use owncord_core::presence::StatusTimer;
use owncord_core::{
    ConnectionState, Connector, DeltaView, ServerSession, SessionConfig, SessionHandle,
    SessionParams, SharedAccumulator, Socket, VisiblePanes, WARM_SAVE_EVERY, Warm, WarmSink,
    WarmStart,
};
use owncord_persist::{SnapshotChannel, SnapshotFile, SnapshotUnread};
use owncord_proto::payloads::UserStatus;
use owncord_proto::{ChannelId, SessionId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_transport::TransportError;
use secrecy::SecretString;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const TOKEN: &str = "device-a";

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

/// Records saves; the first `fail` of them report a failed write.
#[derive(Default)]
struct Saves(Mutex<Vec<WarmStart>>, AtomicU32);

impl Saves {
    fn all(&self) -> Vec<WarmStart> {
        self.0.lock().unwrap().clone()
    }
}

impl WarmSink for Saves {
    fn save(&self, warm: WarmStart) -> BoxFuture<'static, bool> {
        self.0.lock().unwrap().push(warm);
        let ok = self
            .1
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_err();
        Box::pin(async move { ok })
    }
}

/// The seed: `general` under an old name, a channel the server no longer
/// has, and counters the server no longer has.
fn seed() -> WarmStart {
    let channel = |id: i64, name: &str| SnapshotChannel {
        id,
        name: name.into(),
        kind: "text".into(),
        position: id,
        ..SnapshotChannel::default()
    };
    WarmStart::from_file(&SnapshotFile {
        channels: vec![channel(1, "old-general"), channel(99, "gone")],
        unread: vec![
            SnapshotUnread {
                channel: 1,
                unread: 3,
                ..SnapshotUnread::default()
            },
            SnapshotUnread {
                channel: 99,
                unread: 5,
                ..SnapshotUnread::default()
            },
        ],
        last_channel: Some(99),
        idle_chosen: false,
        status_timer: None,
        status_told: None,
    })
}

struct Harness {
    session: Option<ServerSession>,
    handle: SessionHandle,
    acc: Arc<SharedAccumulator>,
    view: DeltaView,
    panes: watch::Sender<VisiblePanes>,
    saves: Arc<Saves>,
    _voice: mpsc::Receiver<owncord_core::VoiceSignal>,
}

/// A server that never answers the dial.
struct Unreachable;

impl Connector for Unreachable {
    fn connect(&self) -> BoxFuture<'static, Result<Socket, TransportError>> {
        Box::pin(std::future::pending())
    }
}

impl Harness {
    fn new(seed: Option<WarmStart>) -> Self {
        let server = FakeServer::new();
        server.add_account(TOKEN, 7, "me");
        Self::over(server.clone(), seed, Arc::new(MemConnector::new(server)))
    }

    fn with(seed: Option<WarmStart>, connector: Arc<dyn Connector>) -> Self {
        let server = FakeServer::new();
        server.add_account(TOKEN, 7, "me");
        Self::over(server, seed, connector)
    }

    fn over(server: FakeServer, seed: Option<WarmStart>, connector: Arc<dyn Connector>) -> Self {
        let sid = SessionId::new(1).unwrap();
        let acc = Arc::new(SharedAccumulator::new(|| {}));
        let (voice_tx, voice) = mpsc::channel(64);
        let (panes, panes_rx) = watch::channel(VisiblePanes {
            session_id: Some(sid),
            main_channel: Some(ch(1)),
            ..VisiblePanes::default()
        });
        let saves = Arc::new(Saves::default());
        let session = ServerSession::spawn(SessionParams {
            session_id: sid,
            token: SecretString::from(TOKEN),
            identity_public_key: None,
            config: SessionConfig::default(),
            connector,
            history: server.history(),
            dms: server.dms(),
            assets: server.assets(),
            profile_source: server.profile(),
            privacy_source: server.privacy(),
            channels_source: server.channel_routes(),
            warm: Some(Warm {
                seed,
                sink: saves.clone(),
            }),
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
            saves,
            _voice: voice,
        }
    }

    fn pump(&mut self) {
        let groups = self.acc.take_all();
        self.view.apply_all(groups.iter());
    }

    fn tree(&mut self) -> Vec<(i64, String)> {
        self.pump();
        self.view
            .channels
            .iter()
            .map(|c| (c.id.get(), c.name.to_string()))
            .collect()
    }

    async fn until(&mut self, what: &str, mut f: impl FnMut(&mut Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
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

    async fn finish(&mut self) {
        let s = self.session.take().unwrap();
        let _ = s.finish(Duration::from_secs(2)).await;
    }
}

/// Edge case 1: the seed is stale. It shows before the first `ready`
/// (the whole first group), and `ready` removes the channel that is gone,
/// renames the one that changed and zeroes counters the server no longer
/// has.
#[tokio::test(start_paused = true)]
async fn the_seed_shows_first_and_ready_replaces_it() {
    let mut offline = Harness::with(Some(seed()), Arc::new(Unreachable));
    offline.until("the seed", |h| !h.tree().is_empty()).await;
    assert_eq!(
        offline.tree(),
        [(1, "old-general".to_owned()), (99, "gone".to_owned())]
    );
    assert_eq!(offline.view.unread.get(&ch(1)).map(|u| u.unread), Some(3));
    assert_eq!(offline.view.unread.get(&ch(99)).map(|u| u.unread), Some(5));
    offline.finish().await;

    let mut h = Harness::new(Some(seed()));
    h.connected().await;
    h.until("the server's tree", |h| {
        h.tree().iter().map(|(id, _)| *id).collect::<Vec<_>>() == [1, 2, 10]
    })
    .await;
    assert_eq!(h.tree()[0].1, "general");
    assert_eq!(h.view.unread.get(&ch(1)).map(|u| u.unread), Some(0));
    assert!(!h.view.unread.contains_key(&ch(99)));
    h.finish().await;
}

/// UI-84: a status whose time ran out while the app was closed ends at the
/// next start; when the account has another status by then, that one stays.
#[tokio::test(start_paused = true)]
async fn a_status_that_ran_out_while_closed_ends_at_the_next_start() {
    let past = StatusTimer::new(UserStatus::Dnd, 1_799_999_000_000);
    for (account, sent) in [("dnd", 1), ("idle", 0)] {
        let server = FakeServer::new();
        server.add_account(TOKEN, 7, "me");
        server.choose_status(7, account);
        let mut warm = seed();
        warm.status_timer = past;
        let connector = Arc::new(MemConnector::new(server.clone()));
        let mut h = Harness::over(server.clone(), Some(warm), connector);
        h.connected().await;
        tokio::time::sleep(Duration::from_secs(90)).await;
        let frames = server.client_frames("presence_update");
        assert_eq!(frames.len(), sent, "{account}");
        assert!(frames.iter().all(|f| f["payload"]["status"] == "online"));
        assert_eq!(h.saves.all().last().and_then(|w| w.status_timer), None);
        h.finish().await;
    }
}

/// Edge case 2: saves race the connection. Nothing is saved before the
/// first `ready` (the seed stays on disk if the server never answers);
/// after it, a changed warm start is saved at most every 30 s, an
/// unchanged one never, and the change just before the end is saved by
/// the end.
#[tokio::test(start_paused = true)]
async fn saves_wait_for_ready_then_come_at_most_every_30_s_and_at_the_end() {
    let mut h = Harness::new(Some(seed()));
    h.connected().await;
    tokio::time::sleep(WARM_SAVE_EVERY - Duration::from_secs(1)).await;
    assert!(h.saves.all().is_empty(), "no save within 30 s of ready");

    tokio::time::sleep(Duration::from_secs(2)).await;
    let saves = h.saves.all();
    assert_eq!(saves.len(), 1);
    let ids: Vec<i64> = saves[0].channels.iter().map(|c| c.id.get()).collect();
    assert_eq!(ids, [1, 2, 10]);
    // The seed's last channel is gone; the open pane's channel counts.
    assert_eq!(saves[0].last_channel, Some(ch(1)));
    assert!(saves[0].channels.iter().all(|c| c.can_send.is_none()));

    tokio::time::sleep(WARM_SAVE_EVERY * 2).await;
    assert_eq!(h.saves.all().len(), 1, "unchanged: not saved again");

    h.panes.send_modify(|p| p.main_channel = Some(ch(2)));
    tokio::time::sleep(Duration::from_millis(10)).await;
    h.finish().await;
    let saves = h.saves.all();
    assert_eq!(saves.len(), 2);
    assert_eq!(saves[1].last_channel, Some(ch(2)));
}

/// A session that never reached `ready` saves nothing, even at its end.
#[tokio::test(start_paused = true)]
async fn a_session_that_never_connected_saves_nothing() {
    let mut h = Harness::new(Some(seed()));
    h.finish().await;
    assert!(h.saves.all().is_empty());
}

/// A save that failed is tried again at the next tick even though nothing
/// changed, and only once it went through do unchanged ticks stop.
#[tokio::test(start_paused = true)]
async fn a_failed_save_is_tried_again() {
    let mut h = Harness::new(None);
    h.saves.1.store(1, Ordering::SeqCst);
    h.connected().await;
    tokio::time::sleep(WARM_SAVE_EVERY + Duration::from_secs(1)).await;
    assert_eq!(h.saves.all().len(), 1);
    tokio::time::sleep(WARM_SAVE_EVERY).await;
    assert_eq!(h.saves.all().len(), 2, "tried again after the failure");
    tokio::time::sleep(WARM_SAVE_EVERY * 2).await;
    assert_eq!(h.saves.all().len(), 2);
    h.finish().await;
}

/// A dial that hangs holds nothing up: a message typed meanwhile is taken.
#[tokio::test(start_paused = true)]
async fn a_message_is_taken_while_the_session_dials() {
    let mut h = Harness::with(Some(seed()), Arc::new(Unreachable));
    h.until("the seed", |h| !h.tree().is_empty()).await;
    let ticket = h
        .handle
        .send_message(ch(1), "typed offline".to_owned())
        .unwrap();
    let taken = tokio::time::timeout(Duration::from_secs(5), ticket.result).await;
    assert!(matches!(taken, Ok(Ok(_))), "{taken:?}");
    h.finish().await;
}
