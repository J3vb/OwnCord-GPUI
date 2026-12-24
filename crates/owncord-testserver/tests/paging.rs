//! History paging (section 4.8) through the session command path against
//! the fake server: older pages up to the channel's first message, and a
//! live message arriving between pages.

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
    ConnectionState, DeltaView, HistoryEdge, ServerSession, SessionCommand, SessionConfig,
    SessionHandle, SessionParams, SharedAccumulator, VisiblePanes, WindowKey,
};
use owncord_proto::{ChannelId, SessionId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use secrecy::SecretString;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const TOKEN: &str = "device-a";
const ME: i64 = 7;

fn w() -> WindowKey {
    WindowKey(ChannelId::new(1).unwrap())
}

struct Harness {
    session: Option<ServerSession>,
    handle: SessionHandle,
    acc: Arc<SharedAccumulator>,
    view: DeltaView,
    _panes: watch::Sender<VisiblePanes>,
    _voice: mpsc::Receiver<owncord_core::VoiceSignal>,
}

impl Harness {
    fn new(server: &FakeServer) -> Self {
        let sid = SessionId::new(1).unwrap();
        let acc = Arc::new(SharedAccumulator::new(|| {}));
        let (voice_tx, voice) = mpsc::channel(16);
        let (panes, panes_rx) = watch::channel(VisiblePanes {
            session_id: Some(sid),
            main_channel: Some(ChannelId::new(1).unwrap()),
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
            _panes: panes,
            _voice: voice,
        }
    }

    fn ids(&mut self) -> Vec<i64> {
        let groups = self.acc.take_all();
        self.view.apply_all(groups.iter());
        self.view.server_ids(w())
    }

    fn older(&self) -> Option<HistoryEdge> {
        self.view.history.get(&w()).map(|e| e.0)
    }

    async fn until(&mut self, what: &str, mut f: impl FnMut(&mut Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(120);
        while !f(self) {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn finish(mut self) {
        let s = self.session.take().unwrap();
        let _ = s.finish(Duration::from_secs(2)).await;
    }
}

#[tokio::test(start_paused = true)]
async fn older_pages_reach_the_first_message_with_a_live_message_between() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    for i in 0..250 {
        server.post(1, 2, &format!("m{i}"));
    }
    let all = server.message_ids(1);
    let mut h = Harness::new(&server);
    h.until("connected", |h| {
        matches!(
            *h.handle.state().borrow(),
            ConnectionState::Connected { .. }
        )
    })
    .await;
    let newest: Vec<i64> = all[all.len() - 100..].to_vec();
    h.until("newest page", |h| h.ids() == newest).await;
    assert_eq!(h.older(), Some(HistoryEdge::More));

    h.handle
        .command(SessionCommand::LoadOlder { window: w() })
        .unwrap();
    h.until("first older page", |h| h.ids().len() == 200).await;
    let live = server.post(1, 2, "live");
    h.until("live row at the bottom", |h| h.ids().last() == Some(&live))
        .await;
    h.handle
        .command(SessionCommand::LoadOlder { window: w() })
        .unwrap();
    let mut want = all.clone();
    want.push(live);
    h.until("every message", |h| h.ids() == want).await;
    h.until("older edge reached", |h| {
        h.ids();
        h.older() == Some(HistoryEdge::End)
    })
    .await;
    h.finish().await;
}

/// A full resync replays nothing: rows the reader paged back to are read
/// again, so a delete missed meanwhile reaches them and nothing else moves.
#[tokio::test(start_paused = true)]
async fn a_full_resync_reads_the_older_rows_again() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    for i in 0..250 {
        server.post(1, 2, &format!("m{i}"));
    }
    let mut want = server.message_ids(1)[50..].to_vec();
    let mut h = Harness::new(&server);
    h.until("newest page", |h| h.ids().len() == 100).await;
    h.handle
        .command(SessionCommand::LoadOlder { window: w() })
        .unwrap();
    h.until("first older page", |h| h.ids() == want).await;

    server.restart_process(1);
    let gone = want.remove(20);
    server.delete(1, gone);
    want.push(server.post(1, 2, "after"));
    h.until("the delete and the new message", |h| h.ids() == want)
        .await;
    assert_eq!(h.older(), Some(HistoryEdge::More));
    h.finish().await;
}

/// Every row on screen is deleted: the messages above them take their place.
#[tokio::test(start_paused = true)]
async fn a_purge_of_all_that_is_shown_brings_the_older_messages() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    for i in 0..150 {
        server.post(1, 2, &format!("m{i}"));
    }
    let all = server.message_ids(1);
    let mut h = Harness::new(&server);
    h.until("newest page", |h| h.ids() == all[50..]).await;
    // Past the second read of a channel just opened.
    tokio::time::sleep(Duration::from_secs(5)).await;
    for id in &all[50..] {
        server.delete(1, *id);
    }
    h.until("the page above", |h| h.ids() == all[..50]).await;
    h.until("the start", |h| h.older() == Some(HistoryEdge::End))
        .await;
    h.finish().await;
}
