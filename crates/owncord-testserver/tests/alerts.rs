//! Alert inputs (design note `docs/architecture-notes/platform.md` section
//! 5): the session offers live `chat_message`s, new `channel_activity`
//! entries and `mention_count` changes, never a resume's replayed frames.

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

use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_core::presence::PresenceChange;
use owncord_core::{
    AlertSink, ConnectionState, LiveAlert, ServerSession, SessionCommand, SessionConfig,
    SessionHandle, SessionParams, SharedAccumulator, VisiblePanes, WallClock,
};
use owncord_proto::payloads::UserStatus;
use owncord_proto::{ChannelId, SessionId, WsErrorCode};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use secrecy::SecretString;
use serde_json::json;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const TOKEN: &str = "device-a";
const ME: i64 = 7;
const NOW: u64 = 1_800_000_000_000;

#[derive(Default)]
struct Collect(Mutex<Vec<LiveAlert>>);

impl AlertSink for Collect {
    fn offer(&self, _session: SessionId, alert: LiveAlert) {
        self.0.lock().unwrap().push(alert);
    }
}

impl Collect {
    fn messages(&self) -> Vec<i64> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|a| match a {
                LiveAlert::Message(m) => Some(m.id.get()),
                _ => None,
            })
            .collect()
    }

    fn activity(&self) -> Vec<(i64, i64)> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|a| match a {
                LiveAlert::Activity(e) => Some(e.to_vec()),
                _ => None,
            })
            .flatten()
            .map(|e| (e.channel_id.get(), e.message_id.get()))
            .collect()
    }

    fn mentions(&self) -> Vec<(i64, u32, u32)> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|a| match a {
                LiveAlert::MentionCount {
                    channel,
                    previous,
                    count,
                } => Some((channel.get(), *previous, *count)),
                _ => None,
            })
            .collect()
    }
}

struct Harness {
    server: FakeServer,
    conn: MemConnector,
    session: Option<ServerSession>,
    handle: SessionHandle,
    alerts: Arc<Collect>,
    clock: ManualClock,
    _panes: watch::Sender<VisiblePanes>,
    _voice: mpsc::Receiver<owncord_core::VoiceSignal>,
}

impl Harness {
    fn new() -> Self {
        let server = FakeServer::new();
        server.add_account(TOKEN, ME, "me");
        let conn = MemConnector::new(server.clone());
        let sid = SessionId::new(1).unwrap();
        let (voice_tx, voice) = mpsc::channel(64);
        let (panes, panes_rx) = watch::channel(VisiblePanes {
            session_id: Some(sid),
            main_channel: Some(ChannelId::new(1).unwrap()),
            window_focused: true,
            main_at_bottom: true,
            ..VisiblePanes::default()
        });
        let alerts = Arc::new(Collect::default());
        let clock = ManualClock::new(NOW);
        let session = ServerSession::spawn(SessionParams {
            session_id: sid,
            token: SecretString::from(TOKEN),
            identity_public_key: None,
            config: SessionConfig::default(),
            connector: Arc::new(conn.clone()),
            history: server.history(),
            dms: server.dms(),
            assets: server.assets(),
            profile_source: server.profile(),
            privacy_source: server.privacy(),
            channels_source: server.channel_routes(),
            warm: None,
            unsent: None,
            clock: Arc::new(clock.clone()),
            sink: Arc::new(SharedAccumulator::new(|| {})),
            alerts: Some(alerts.clone() as Arc<dyn AlertSink>),
            voice: voice_tx,
            panes: panes_rx,
            first_sign_in: false,
            leave_owed: false,
            rng_seed: Some(42),
            parent: CancellationToken::new(),
        });
        Self {
            server,
            conn,
            handle: session.handle(),
            session: Some(session),
            alerts,
            clock,
            _panes: panes,
            _voice: voice,
        }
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
                h.handle.state().borrow().clone(),
                ConnectionState::Connected { .. }
            )
        })
        .await;
    }

    /// A sequenced `chat_message` from user 2, sent `ago_ms` before now.
    fn post(&self, channel: i64, id: i64, ago_ms: u64) {
        let sent = self.clock.now_ms() - ago_ms;
        let at = jiff::Timestamp::from_millisecond(i64::try_from(sent).unwrap()).unwrap();
        self.server.broadcast(
            "chat_message",
            json!({"id": id, "channel_id": channel, "user": {"id": 2, "username": "u"},
                "content": "x", "timestamp": at.strftime("%Y-%m-%d %H:%M:%S").to_string()}),
        );
    }

    fn unsequenced(&self, kind: &str, payload: serde_json::Value) {
        self.server
            .inject(&json!({"type": kind, "payload": payload}).to_string());
    }

    async fn finish(mut self) {
        let s = self.session.take().unwrap();
        let _ = s.finish(Duration::from_secs(2)).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_live_message_is_offered_and_a_replayed_one_is_not() {
    let mut h = Harness::new();
    h.connected().await;
    h.post(1, 100, 0);
    h.until("live message", |h| h.alerts.messages() == [100])
        .await;
    // Missed while offline: replayed on resume, stamped before it.
    h.conn.fail_next_dials(1);
    h.server.cut_all();
    h.post(2, 101, 1_000);
    h.until("resume", |h| h.server.client_frames("auth").len() >= 2)
        .await;
    h.connected().await;
    // The server's times are whole seconds: a message in the same second as
    // the resume cannot be told from a missed one.
    tokio::time::sleep(Duration::from_secs(1)).await;
    h.post(2, 102, 0);
    h.until("message after the resume", |h| {
        h.alerts.messages().contains(&102)
    })
    .await;
    assert_eq!(h.alerts.messages(), [100, 102], "101 was replayed");
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn activity_offers_only_entries_newer_than_the_channel_knew() {
    let mut h = Harness::new();
    h.connected().await;
    let entry = |c: i64, m: i64| {
        json!({"channel_id": c, "message_id": m, "author_id": 2,
            "mentions_you": false, "mentions_everyone": false})
    };
    h.unsequenced(
        "channel_activity",
        json!({"channels": [entry(2, 50), entry(99, 7)]}),
    );
    h.until("activity", |h| h.alerts.activity().len() == 2)
        .await;
    h.unsequenced(
        "channel_activity",
        json!({"channels": [entry(2, 50), entry(2, 49), entry(2, 52), entry(2, 51), entry(99, 7)]}),
    );
    h.until("second activity", |h| h.alerts.activity().len() > 2)
        .await;
    assert_eq!(
        h.alerts.activity(),
        [(2, 50), (99, 7), (2, 52)],
        "a seen or older entry is not offered, within a frame too"
    );
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_mention_total_change_carries_the_previous_total() {
    let mut h = Harness::new();
    h.connected().await;
    h.unsequenced("mention_count", json!({"channel_id": 2, "count": 2}));
    h.unsequenced("mention_count", json!({"channel_id": 2, "count": 2}));
    h.unsequenced("mention_count", json!({"channel_id": 2, "count": 1}));
    h.unsequenced("mention_count", json!({"channel_id": 99, "count": 3}));
    h.until("mention totals", |h| h.alerts.mentions().len() >= 3)
        .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        h.alerts.mentions(),
        [(2, 0, 2), (2, 2, 1), (99, 0, 3)],
        "an unchanged total offers nothing; an untracked id (a thread) starts from 0"
    );
    h.finish().await;
}

/// A custom status the server refuses is said, with the reason. Edge cases:
/// a status alone and one that only came too soon say nothing.
#[tokio::test(start_paused = true)]
async fn a_refused_custom_status_is_said() {
    let mut h = Harness::new();
    h.connected().await;
    let set = |h: &Harness, text: Option<&str>| {
        h.handle
            .command(SessionCommand::SetPresence(PresenceChange {
                status: Some(UserStatus::Dnd),
                custom_status: text.map(str::to_owned),
                ..PresenceChange::default()
            }))
            .unwrap();
    };
    let refused = |h: &Harness| -> Vec<Option<WsErrorCode>> {
        (h.alerts.0.lock().unwrap().iter())
            .filter_map(|a| match a {
                LiveAlert::StatusRefused(code) => Some(*code),
                _ => None,
            })
            .collect()
    };
    let sent = |h: &Harness| h.server.client_frames("presence_update").len();
    h.server.script(|s| s.refuse_status = Some("TIMED_OUT"));
    h.server.spend_presence_budget(ME);
    set(&h, Some("lunch"));
    h.until("too soon", |h| sent(h) == 1).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(refused(&h), [], "it waits for the next window");
    h.until("refused", |h| !refused(h).is_empty()).await;
    assert_eq!(refused(&h), [Some(WsErrorCode::TimedOut)]);
    set(&h, None);
    h.until("status alone", |h| sent(h) == 3).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(refused(&h).len(), 1);
    h.finish().await;
}
