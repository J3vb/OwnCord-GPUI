//! Session suite (section 12): `ServerSession` against the scripted fake
//! server. Liveness, backoff, wake and restart timing run in memory under
//! paused tokio time (G-120); one test runs the real TLS transport.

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
use std::sync::atomic::Ordering;
use std::time::Duration;

use owncord_core::presence::PresenceChange;
use owncord_core::{
    ConnectionState, Connector, DeltaView, FailReason, HistoryEdge, HistorySource, MessageKey,
    RowState, ServerSession, SessionCommand, SessionConfig, SessionHandle, SessionParams,
    SharedAccumulator, TerminalReason, TransportConnector, VisiblePanes, VoiceFrame, VoiceSignal,
    WindowKey,
};
use owncord_proto::payloads::{UserStatus, VoiceSpeak, VoiceWatching};
use owncord_proto::{ChannelId, ClientMessageId, SessionId, WsErrorCode};
use owncord_testserver::{FakeServer, ManualClock, MemConnector, TlsFake};
use owncord_transport::Unreached;
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const TOKEN: &str = "device-a";
const ME: i64 = 7;

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

struct Harness {
    server: FakeServer,
    conn: Option<MemConnector>,
    session: Option<ServerSession>,
    handle: SessionHandle,
    acc: Arc<SharedAccumulator>,
    view: DeltaView,
    voice: mpsc::Receiver<VoiceSignal>,
    panes: watch::Sender<VisiblePanes>,
    clock: ManualClock,
}

fn server() -> FakeServer {
    let s = FakeServer::new();
    s.add_account(TOKEN, ME, "me");
    s
}

impl Harness {
    fn mem(server: FakeServer) -> Self {
        let conn = MemConnector::new(server.clone());
        let mut h = Self::with(server.clone(), Arc::new(conn.clone()), server.history());
        h.conn = Some(conn);
        h
    }

    fn with(
        server: FakeServer,
        connector: Arc<dyn Connector>,
        history: Arc<dyn HistorySource>,
    ) -> Self {
        Self::with_opts(server, connector, history, |_| {}, 256)
    }

    /// In memory, with the initial panes changed by `panes` and a voice
    /// queue of `voice_cap`.
    fn mem_opts(
        server: FakeServer,
        panes: impl FnOnce(&mut VisiblePanes),
        voice_cap: usize,
    ) -> Self {
        let conn = MemConnector::new(server.clone());
        let history = server.history();
        let mut h = Self::with_opts(server, Arc::new(conn.clone()), history, panes, voice_cap);
        h.conn = Some(conn);
        h
    }

    fn with_opts(
        server: FakeServer,
        connector: Arc<dyn Connector>,
        history: Arc<dyn HistorySource>,
        edit_panes: impl FnOnce(&mut VisiblePanes),
        voice_cap: usize,
    ) -> Self {
        Self::with_first(server, connector, history, edit_panes, voice_cap, false)
    }

    /// `first`: the first sign-in, which gives up at its deadline.
    fn with_first(
        server: FakeServer,
        connector: Arc<dyn Connector>,
        history: Arc<dyn HistorySource>,
        edit_panes: impl FnOnce(&mut VisiblePanes),
        voice_cap: usize,
        first: bool,
    ) -> Self {
        let sid = SessionId::new(1).unwrap();
        let acc = Arc::new(SharedAccumulator::new(|| {}));
        let (voice_tx, voice) = mpsc::channel(voice_cap);
        let mut initial = VisiblePanes {
            session_id: Some(sid),
            main_channel: Some(ch(1)),
            window_focused: true,
            main_at_bottom: true,
            ..VisiblePanes::default()
        };
        edit_panes(&mut initial);
        let (panes, panes_rx) = watch::channel(initial);
        let clock = ManualClock::new(1_800_000_000_000);
        let session = ServerSession::spawn(SessionParams {
            session_id: sid,
            token: SecretString::from(TOKEN),
            identity_public_key: None,
            config: SessionConfig::default(),
            connector,
            history,
            dms: server.dms(),
            assets: server.assets(),
            profile_source: server.profile(),
            privacy_source: server.privacy(),
            channels_source: server.channel_routes(),
            warm: None,
            unsent: None,
            clock: Arc::new(clock.clone()),
            sink: acc.clone(),
            alerts: None,
            voice: voice_tx,
            panes: panes_rx,
            first_sign_in: first,
            leave_owed: false,
            rng_seed: Some(42),
            parent: CancellationToken::new(),
        });
        Self {
            server,
            conn: None,
            handle: session.handle(),
            session: Some(session),
            acc,
            view: DeltaView::default(),
            voice,
            panes,
            clock,
        }
    }

    fn conn(&self) -> &MemConnector {
        self.conn.as_ref().unwrap()
    }

    /// Applies everything pending to the view.
    fn pump(&mut self) {
        let groups = self.acc.take_all();
        self.view.apply_all(groups.iter());
    }

    fn ids(&mut self, channel: i64) -> Vec<i64> {
        self.pump();
        self.view.server_ids(WindowKey(ch(channel)))
    }

    fn state(&self) -> ConnectionState {
        self.handle.state().borrow().clone()
    }

    /// When an announced restart drops the connection.
    fn restart_at(&self) -> Option<Instant> {
        match self.state() {
            ConnectionState::Connected { restart_at, .. } => restart_at.map(Instant::from_std),
            _ => None,
        }
    }

    async fn until(&mut self, what: &str, limit: Duration, mut f: impl FnMut(&mut Self) -> bool) {
        let end = Instant::now() + limit;
        loop {
            if f(self) {
                return;
            }
            assert!(
                Instant::now() < end,
                "timed out waiting for {what}; state {:?}",
                self.state()
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn connected(&mut self) {
        self.until("connected", Duration::from_secs(120), |h| {
            matches!(h.state(), ConnectionState::Connected { .. })
        })
        .await;
    }

    async fn window(&mut self, channel: i64, expect: &[i64]) {
        let want = expect.to_vec();
        self.until("window rows", Duration::from_secs(120), |h| {
            h.ids(channel) == want
        })
        .await;
    }

    fn auths(&self) -> Vec<Value> {
        self.server.client_frames("auth")
    }

    async fn finish(mut self) {
        let s = self.session.take().unwrap();
        let _ = s.finish(Duration::from_secs(2)).await;
    }
}

fn assert_strictly_increasing(ids: &[i64]) {
    assert!(
        ids.windows(2).all(|w| w[0] < w[1]),
        "rows out of order or duplicated: {ids:?}"
    );
}

// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn fresh_connect_applies_ready_and_opens_the_window() {
    let server = server();
    let a = server.post(1, 2, "one");
    let b = server.post(1, 2, "two");
    let mut h = Harness::mem(server);
    h.connected().await;
    h.window(1, &[a, b]).await;
    h.pump();
    assert_eq!(h.view.channels.len(), 3);
    let auth = &h.auths()[0]["payload"];
    assert_eq!(auth["last_seq"], 0);
    assert_eq!(auth["epoch"], u64::from(owncord_proto::PROTOCOL_EPOCH));
    assert_eq!(auth["active_channel_id"], 1);
    // Live messages arrive in order.
    let c = h.server.post(1, 2, "three");
    h.window(1, &[a, b, c]).await;
    h.finish().await;
}

/// The viewer's typing goes out once an interval per channel, never where
/// they may not send, and what was typed while offline is not sent later.
#[tokio::test(start_paused = true)]
async fn typing_is_spaced_per_channel_and_never_sent_late() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.server.inject(
        &json!({"type": "channel_create", "payload": {"id": 40, "name": "news",
            "type": "text", "position": 9, "can_send": false}})
        .to_string(),
    );
    h.until("the read-only channel", Duration::from_secs(5), |h| {
        h.pump();
        h.view.channels.len() == 4
    })
    .await;
    let typed = |h: &Harness| -> Vec<i64> {
        h.server
            .client_frames("typing_start")
            .iter()
            .map(|f| f["payload"]["channel_id"].as_i64().unwrap())
            .collect()
    };
    let say = |h: &Harness, channel: i64| {
        h.handle
            .command(SessionCommand::Typing {
                channel: ch(channel),
            })
            .unwrap();
    };
    for _ in 0..5 {
        say(&h, 1);
    }
    say(&h, 40);
    say(&h, 2);
    h.until("both channels", Duration::from_secs(1), |h| {
        typed(h) == [1, 2]
    })
    .await;
    tokio::time::sleep(Duration::from_millis(3200)).await;
    say(&h, 1);
    h.until("the next interval", Duration::from_secs(1), |h| {
        typed(h) == [1, 2, 1]
    })
    .await;

    tokio::time::sleep(Duration::from_millis(3200)).await;
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    h.until("offline", Duration::from_secs(5), |h| {
        !matches!(h.state(), ConnectionState::Connected { .. })
    })
    .await;
    say(&h, 1);
    h.connected().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(typed(&h), [1, 2, 1], "nothing typed offline goes out");
    say(&h, 1);
    h.until("typing again", Duration::from_secs(1), |h| {
        typed(h) == [1, 2, 1, 1]
    })
    .await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn resume_replays_missed_events_from_the_buffer() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    let seq_before = h.server.seq();
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    let b = h.server.post(1, 2, "b");
    let c = h.server.post(1, 2, "c");
    h.until("second auth", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.window(1, &[a, b, c]).await;
    assert_eq!(h.auths()[1]["payload"]["last_seq"], seq_before);
    assert_eq!(h.handle.counters().duplicates.load(Ordering::SeqCst), 0);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn replay_none_with_a_lower_seq_starts_a_new_epoch() {
    let mut h = Harness::mem(server());
    h.connected().await;
    for i in 0..5 {
        h.server.post(1, 2, &format!("old {i}"));
    }
    h.until("old rows", Duration::from_secs(10), |h| h.ids(1).len() == 5)
        .await;
    // The server process restarts with its counter back at 0.
    h.server.restart_process(0);
    h.until("second auth", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    assert_eq!(h.auths()[1]["payload"]["last_seq"], 5);
    // seq 1 of the new epoch must apply, not count as a duplicate.
    let fresh = h.server.post(1, 2, "new");
    assert_eq!(h.server.seq(), 1);
    h.until("new row", Duration::from_secs(10), |h| {
        h.ids(1).last() == Some(&fresh)
    })
    .await;
    assert_eq!(h.handle.counters().duplicates.load(Ordering::SeqCst), 0);
    // The next resume asks from the new epoch's watermark.
    h.server.cut_all();
    h.until("third auth", Duration::from_secs(60), |h| {
        h.auths().len() >= 3
    })
    .await;
    assert_eq!(h.auths()[2]["payload"]["last_seq"], 1);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_stalled_consumer_loses_nothing_and_stays_ordered() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.window(1, &[]).await;
    // Nobody drains the accumulator while 500 frames arrive.
    let mut ids = Vec::new();
    for i in 0..500 {
        ids.push(h.server.post(1, 2, &format!("m{i}")));
    }
    h.until("applied", Duration::from_secs(30), |h| {
        h.handle.counters().applied.load(Ordering::SeqCst) >= 500
    })
    .await;
    assert!(h.acc.merged_count() > 0, "groups were merged while stalled");
    let rows = h.ids(1);
    assert_eq!(rows, ids);
    assert!(matches!(h.state(), ConnectionState::Connected { .. }));
    assert_eq!(h.auths().len(), 1, "a slow consumer never drops the socket");
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_cseq_gap_resumes_from_the_applied_watermark() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    let watermark = h.server.seq();
    h.server.script(|s| s.skip_cseq = true);
    let b = h.server.post(1, 2, "b");
    h.until("gap resume", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    assert_eq!(h.handle.counters().cseq_gaps.load(Ordering::SeqCst), 1);
    // The connection stayed open and applied the frame that showed the gap;
    // the resume names that watermark, asks for full state, and the server
    // answers with `ready` (protocol.md "Delivery guarantee").
    assert_eq!(h.auths()[1]["payload"]["last_seq"], watermark + 1);
    assert_eq!(h.auths()[1]["payload"]["full_state"], true);
    h.window(1, &[a, b]).await;
    let c = h.server.post(1, 2, "c");
    h.window(1, &[a, b, c]).await;
    assert_eq!(h.handle.counters().duplicates.load(Ordering::SeqCst), 0);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn the_first_sequenced_frame_must_have_cseq_1() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.window(1, &[]).await;
    let msg = json!({"type": "chat_message", "seq": 1, "cseq": 2, "payload": {
        "id": 50, "channel_id": 1, "user": {"id": 2, "username": "u"},
        "content": "x", "timestamp": "2026-12-16 00:00:00"}});
    h.server.inject(&msg.to_string());
    h.until("gap", Duration::from_secs(5), |h| {
        h.handle.counters().cseq_gaps.load(Ordering::SeqCst) == 1
    })
    .await;
    h.until("gap resume", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn server_busy_waits_at_least_retry_after_and_stays_quiet() {
    let server = server();
    server.script(|s| {
        s.busy = 2;
        s.busy_ms = 3_000;
    });
    let start = Instant::now();
    let mut h = Harness::mem(server);
    let mut saw_busy = false;
    h.until("connected", Duration::from_secs(60), |h| {
        saw_busy |= h.state() == ConnectionState::ServerBusy;
        matches!(h.state(), ConnectionState::Connected { .. })
    })
    .await;
    assert!(saw_busy);
    assert_eq!(h.server.auth_count(), 3);
    let times = h.conn().dial_times();
    for w in times.windows(2) {
        assert!(
            w[1] - w[0] >= Duration::from_millis(3_000),
            "{:?}",
            w[1] - w[0]
        );
    }
    assert!(start.elapsed() >= Duration::from_secs(6));
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn server_restart_redials_after_delay_plus_spread_and_network_up_does_not_shorten() {
    let mut h = Harness::mem(server());
    h.connected().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    while h.voice.try_recv().is_ok() {}
    let notice = Instant::now();
    h.server.restart_notice(5, 2_000);
    h.until("countdown", Duration::from_secs(1), |h| {
        h.restart_at().is_some()
    })
    .await;
    // Everything still works until the drop.
    assert!(matches!(h.state(), ConnectionState::Connected { .. }));
    let left = h.restart_at().unwrap() - Instant::now();
    assert!(left <= Duration::from_secs(5), "{left:?}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    h.server.restart_process(100);
    h.until("restart wait", Duration::from_secs(1), |h| {
        matches!(
            h.state(),
            ConnectionState::Reconnecting {
                can_retry_now: false,
                ..
            }
        )
    })
    .await;
    h.handle.command(SessionCommand::NetworkUp).unwrap();
    h.until("redial", Duration::from_secs(30), |h| h.conn().dials() >= 2)
        .await;
    let redial = *h.conn().dial_times().last().unwrap();
    let after = redial - notice;
    assert!(
        after >= Duration::from_secs(5),
        "redialled {after:?} after the notice"
    );
    assert!(
        after <= Duration::from_millis(7_100),
        "redialled {after:?} after the notice"
    );
    h.connected().await;
    // The voice orchestrator learns that the drop followed an announcement.
    let mut resumed = Vec::new();
    h.until("resumed", Duration::from_secs(5), |h| {
        while let Ok(sig) = h.voice.try_recv() {
            if let VoiceSignal::Resumed { after_restart, .. } = sig {
                resumed.push(after_restart);
            }
        }
        !resumed.is_empty()
    })
    .await;
    assert_eq!(resumed, [true]);
    h.finish().await;
}

/// An announcement ends when it is taken back or when the drop does not
/// come, and one replayed by a resume is not shown at all.
#[tokio::test(start_paused = true)]
async fn an_announced_restart_that_does_not_come_is_forgotten() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.server.restart_notice(5, 0);
    h.until("announced", Duration::from_secs(1), |h| {
        h.restart_at().is_some()
    })
    .await;
    h.server.restart_notice(0, 0);
    h.until("taken back", Duration::from_secs(1), |h| {
        h.restart_at().is_none()
    })
    .await;
    h.server.restart_notice(5, 0);
    h.until("announced again", Duration::from_secs(1), |h| {
        h.restart_at().is_some()
    })
    .await;
    h.until("given up", Duration::from_secs(40), |h| {
        h.restart_at().is_none()
    })
    .await;
    assert!(matches!(h.state(), ConnectionState::Connected { .. }));
    assert_eq!(h.conn().dials(), 1);

    h.conn().fail_next_dials(1);
    h.server.cut_all();
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.server.restart_notice(5, 0);
    h.until("resumed", Duration::from_secs(60), |h| h.auths().len() >= 2)
        .await;
    h.connected().await;
    assert_ne!(h.auths()[1]["payload"]["last_seq"], 0, "a resume");
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(h.restart_at(), None);
        assert!(matches!(h.state(), ConnectionState::Connected { .. }));
    }
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn session_replaced_on_the_current_attempt_is_terminal() {
    let mut h = Harness::mem(server());
    h.connected().await;
    // The same device session signs in elsewhere (a newer socket).
    let _other = h.server.virtual_device(TOKEN);
    h.server
        .inject(r#"{"type":"error","payload":{"code":"SESSION_REPLACED","message":"replaced"}}"#);
    h.until("terminal", Duration::from_secs(5), |h| {
        h.state() == ConnectionState::Terminal(TerminalReason::SessionReplaced)
    })
    .await;
    let dials = h.conn().dials();
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(
        h.conn().dials(),
        dials,
        "no redial after a terminal outcome"
    );
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn auth_failure_is_terminal_without_retry() {
    let server = server();
    server.script(|s| s.reject_auth = true);
    let mut h = Harness::mem(server);
    h.until("terminal", Duration::from_secs(30), |h| {
        h.state() == ConnectionState::Terminal(TerminalReason::AuthFailed)
    })
    .await;
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(h.conn().dials(), 1);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn epoch_refusal_is_terminal_and_names_the_epochs() {
    let server = server();
    server.script(|s| s.refuse_epoch = true);
    let mut h = Harness::mem(server);
    h.until("terminal", Duration::from_secs(30), |h| {
        matches!(
            h.state(),
            ConnectionState::Terminal(TerminalReason::EpochUnsupported { .. })
        )
    })
    .await;
    let ConnectionState::Terminal(TerminalReason::EpochUnsupported { server, .. }) = h.state()
    else {
        unreachable!()
    };
    assert_eq!(server, 3);
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(h.conn().dials(), 1);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn half_open_socket_is_dropped_after_the_silence_deadline() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let frozen = Instant::now();
    h.server.freeze_all();
    h.until("redial", Duration::from_secs(120), |h| {
        h.conn().dials() >= 2
    })
    .await;
    let waited = *h.conn().dial_times().last().unwrap() - frozen;
    assert!(
        waited >= Duration::from_secs(60),
        "dropped after {waited:?}"
    );
    assert!(
        waited <= Duration::from_secs(66),
        "dropped after {waited:?}"
    );
    h.connected().await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_wall_clock_jump_shortens_the_deadline_and_marks_the_dial() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let frozen = Instant::now();
    h.server.freeze_all();
    // A suspend: wall time moves ten minutes, monotonic time does not.
    h.clock.jump(600_000);
    h.until("redial", Duration::from_secs(120), |h| {
        h.conn().dials() >= 2
    })
    .await;
    let waited = *h.conn().dial_times().last().unwrap() - frozen;
    // Next heartbeat (<= 30 s) notices, then the 15 s wake deadline.
    assert!(
        waited <= Duration::from_secs(47),
        "redialled after {waited:?}"
    );
    h.until("auth", Duration::from_secs(10), |h| h.auths().len() >= 2)
        .await;
    assert_eq!(h.auths()[1]["payload"]["wake"], true);
    assert!(h.handle.counters().wake_dials.load(Ordering::SeqCst) >= 1);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn an_unreadable_sequenced_frame_asks_for_full_state() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    // A sequenced chat_message whose payload does not decode.
    h.server
        .broadcast_wrong("chat_message", json!({"id": "not a number"}));
    h.until("resync", Duration::from_secs(60), |h| h.auths().len() >= 2)
        .await;
    assert_eq!(h.auths()[1]["payload"]["full_state"], true);
    assert!(h.handle.counters().decode_failures.load(Ordering::SeqCst) >= 1);
    h.connected().await;
    let b = h.server.post(1, 2, "b");
    h.window(1, &[a, b]).await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn an_unreadable_ready_is_said_and_the_full_state_asked_again() {
    let server = server();
    let a = server.post(1, 2, "a");
    server.script(|s| {
        s.ready_patches = vec![json!({"channels": 5}); 2].into();
        s.patches_are_wrong = true;
    });
    let mut h = Harness::mem(server);
    for dial in 1..=2 {
        h.until("unreadable", Duration::from_secs(60), |h| {
            matches!(h.state(), ConnectionState::Unreadable { .. }) && h.auths().len() == dial
        })
        .await;
    }
    // The third one is read, and the window fills.
    h.connected().await;
    h.window(1, &[a]).await;
    assert_eq!(h.auths()[1]["payload"]["full_state"], true);
    assert_eq!(h.auths()[2]["payload"]["full_state"], true);
    // Settled: a later drop resumes.
    h.server.cut_all();
    h.until("resume", Duration::from_secs(60), |h| h.auths().len() == 4)
        .await;
    assert_eq!(h.auths()[3]["payload"].get("full_state"), None);
    h.finish().await;
}

/// The server takes `last_seq: 0` for a client that starts afresh and ends
/// its call: a redial whose last `ready` was not read carries the old one.
/// The state stays "unreadable or trying" until a `ready` was read.
#[tokio::test(start_paused = true)]
async fn an_unreadable_ready_on_a_resync_keeps_the_last_seq() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    h.server.script(|s| {
        s.ready_patches = vec![json!({"channels": 5}); 2].into();
        s.patches_are_wrong = true;
    });
    h.server.restart_process(0);
    let mut seen = Vec::new();
    h.until("a readable ready", Duration::from_secs(120), |h| {
        let state = h.state();
        if h.auths().len() > 2 {
            seen.push(state.clone());
        }
        h.auths().len() == 4 && matches!(state, ConnectionState::Connected { .. })
    })
    .await;
    let connected = |s: &ConnectionState| matches!(s, ConnectionState::Connected { .. });
    assert_eq!(seen.iter().filter(|s| connected(s)).count(), 1, "{seen:?}");
    let last: Vec<_> = h
        .auths()
        .iter()
        .map(|a| a["payload"]["last_seq"].clone())
        .collect();
    assert_eq!(last, [0, 1, 1, 1]);
    let b = h.server.post(1, 2, "b");
    h.until("the new row", Duration::from_secs(10), |h| {
        h.ids(1).last() == Some(&b)
    })
    .await;
    h.finish().await;
}

/// The server sends `ready` once a connection, right after `auth_ok`. A
/// later one changes nothing on that connection: a new one starts afresh.
#[tokio::test(start_paused = true)]
async fn a_second_ready_starts_a_new_connection() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let ready = json!({"capabilities": {}, "channels": []});
    h.server.broadcast_wrong("ready", ready);
    h.until("a new connection", Duration::from_secs(60), |h| {
        h.auths().len() == 2
    })
    .await;
    assert_eq!(h.auths()[1]["payload"]["full_state"], true);
    h.connected().await;
    // The channels it did not list are still there.
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    h.finish().await;
}

/// A server that stays unreadable is not hammered, and Retry now still
/// works.
#[tokio::test(start_paused = true)]
async fn waits_after_an_unreadable_ready_grow_and_can_be_cut_short() {
    let server = server();
    server.script(|s| {
        s.ready_patches = vec![json!({"channels": 5}); 5].into();
        s.patches_are_wrong = true;
    });
    let mut h = Harness::mem(server);
    let mut retry_at = None;
    h.until("a long wait", Duration::from_secs(300), |h| {
        if let ConnectionState::Unreadable { retry_at: at } = h.state()
            && h.auths().len() == 5
        {
            retry_at = Some(at);
        }
        retry_at.is_some()
    })
    .await;
    let left = retry_at.unwrap() - Instant::now().into_std();
    assert!(left > Duration::from_secs(1), "{left:?}");
    h.handle.command(SessionCommand::NetworkUp).unwrap();
    h.until("redial", Duration::from_millis(50), |h| {
        h.auths().len() == 6
    })
    .await;
    h.connected().await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_bad_entry_in_ready_costs_only_itself() {
    let server = server();
    let a = server.post(1, 2, "a");
    server.script(|s| {
        s.ready_patches = vec![json!({
            "dm_channels": [{"channel_id": "?"}],
            "roles": [{"id": 4, "name": "member"}, {"id": "?"}],
        })]
        .into();
        s.patches_are_wrong = true;
    });
    let mut h = Harness::mem(server);
    h.connected().await;
    h.window(1, &[a]).await;
    assert_eq!(h.view.channels.len(), 3);
    assert_eq!(h.view.roles.len(), 1);
    assert_eq!(h.auths().len(), 1, "no redial");
    let failures = &h.handle.counters().decode_failures;
    assert_eq!(failures.load(Ordering::SeqCst), 2);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn an_unknown_replay_source_still_connects() {
    let server = server();
    let a = server.post(1, 2, "a");
    server.script(|s| s.auth_ok_patch = Some(json!({"replay_source": "archive"})));
    let mut h = Harness::mem(server);
    h.connected().await;
    h.window(1, &[a]).await;
    let b = h.server.post(1, 2, "b");
    h.window(1, &[a, b]).await;
    assert_eq!(h.auths().len(), 1);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn focus_changed_while_offline_is_sent_after_auth_ok() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.conn().fail_next_dials(2);
    h.server.cut_all();
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.panes.send_modify(|p| p.main_channel = Some(ch(2)));
    h.until("reconnect", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    assert_eq!(h.auths()[1]["payload"]["active_channel_id"], 2);
    h.until("focus", Duration::from_secs(5), |h| {
        h.server
            .client_frames("channel_focus")
            .last()
            .is_some_and(|f| f["payload"]["channel_id"] == 2)
    })
    .await;
    // Live delivery now follows the new focus.
    let m = h.server.post(2, 2, "two");
    h.window(2, &[m]).await;
    h.finish().await;
}

/// A `thread_focus` over the server's budget is asked again for the thread
/// that is open by then; the refusal of an older one is left alone.
#[tokio::test(start_paused = true)]
async fn a_rate_limited_thread_focus_is_sent_again() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let sent = |h: &Harness| h.server.client_frames("thread_focus");
    let refuse = |h: &Harness, frame: &serde_json::Value| {
        h.server.inject(
            &json!({
                "type": "error",
                "id": frame["id"],
                "payload": {"code": "RATE_LIMITED", "message": "slow down"},
            })
            .to_string(),
        );
    };
    for thread in [50, 51] {
        h.panes.send_modify(|p| p.thread = Some(ch(thread)));
        h.until("focus", Duration::from_secs(5), |h| {
            sent(h)
                .last()
                .is_some_and(|f| f["payload"]["thread_id"] == thread)
        })
        .await;
    }
    let frames = sent(&h);
    refuse(&h, &frames[0]);
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(sent(&h).len(), 2, "not the newest");
    refuse(&h, &frames[1]);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(sent(&h).len(), 2, "not at once");
    h.until("again", Duration::from_secs(5), |h| sent(h).len() == 3)
        .await;
    assert_eq!(sent(&h)[2]["payload"]["thread_id"], 51);
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(sent(&h).len(), 3, "once");
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn outbox_resends_once_with_the_same_id_across_a_full_resync() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.window(1, &[]).await;
    h.server.script(|s| s.swallow_sends = true);
    let ticket = h.handle.send_message(ch(1), "hello".to_owned()).unwrap();
    let cmid = ticket.result.await.unwrap().unwrap();
    h.until("written", Duration::from_secs(5), |h| {
        h.server.client_frames("chat_send").len() == 1
    })
    .await;
    // The echo is visible before the server answers.
    h.pump();
    assert_eq!(h.view.windows[&WindowKey(ch(1))].len(), 1);
    h.server.script(|s| {
        s.swallow_sends = false;
        s.force_full = true;
    });
    h.server.cut_all();
    h.until("acked", Duration::from_secs(60), |h| {
        h.server.message_ids(1).len() == 1
    })
    .await;
    let sends = h.server.client_frames("chat_send");
    assert_eq!(sends.len(), 2, "exactly one re-send");
    assert_eq!(
        sends[0]["payload"]["client_message_id"],
        sends[1]["payload"]["client_message_id"]
    );
    assert_eq!(
        sends[1]["payload"]["client_message_id"],
        json!(cmid.to_string())
    );
    let id = h.server.message_ids(1)[0];
    h.window(1, &[id]).await;
    h.pump();
    assert_eq!(
        h.view.windows[&WindowKey(ch(1))].len(),
        1,
        "echo reconciled, no duplicate"
    );
    h.finish().await;
}

/// Slow mode holds the viewer back from each message the server takes, and
/// again from one it refuses for coming too soon.
#[tokio::test(start_paused = true)]
async fn slow_mode_counts_from_the_server_s_answer() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.window(1, &[]).await;
    h.server.inject(
        &json!({"type": "channel_create", "payload": {"id": 40, "name": "slow", "type": "text",
            "position": 9, "slow_mode": 30, "can_bypass_slow_mode": false}})
        .to_string(),
    );
    h.until("the slow channel", Duration::from_secs(5), |h| {
        h.pump();
        h.view.channels.len() == 4
    })
    .await;
    h.window(40, &[]).await;
    assert!(h.view.slow.is_empty());

    h.handle.send_message(ch(40), "one".to_owned()).unwrap();
    h.until("taken", Duration::from_secs(5), |h| {
        h.pump();
        h.view.slow.contains_key(&ch(40))
    })
    .await;
    let first = h.view.slow[&ch(40)];

    tokio::time::advance(Duration::from_secs(5)).await;
    h.server.script(|s| s.refuse_sends = Some("SLOW_MODE"));
    h.handle.send_message(ch(40), "two".to_owned()).unwrap();
    h.until("refused", Duration::from_secs(5), |h| {
        h.pump();
        h.view.slow[&ch(40)] > first
    })
    .await;
    h.finish().await;
}

/// What was typed offline goes out inside the server's rate limit and slow
/// mode, in order and without a refusal; also over a connection that drops
/// halfway.
#[tokio::test(start_paused = true)]
async fn messages_typed_offline_go_out_paced() {
    let slow = server();
    slow.patch_channel(2, &json!({"slow_mode": 5, "can_bypass_slow_mode": false}));
    let mut h = Harness::mem(slow);
    h.connected().await;
    h.server.cut_all();
    h.until("offline", Duration::from_secs(5), |h| {
        !matches!(h.state(), ConnectionState::Connected { .. })
    })
    .await;
    h.conn().fail_next_dials(1);
    let mut tickets = Vec::new();
    for i in 0..30 {
        let t = h.handle.send_message(ch(1), format!("{i}")).unwrap();
        tickets.push(t);
    }
    for i in 0..3 {
        let t = h.handle.send_message(ch(2), format!("slow {i}")).unwrap();
        tickets.push(t);
    }
    for t in tickets {
        t.result.await.unwrap().unwrap();
    }
    h.connected().await;
    h.until("half", Duration::from_secs(10), |h| {
        h.server.message_ids(1).len() >= 12
    })
    .await;
    h.server.cut_all();
    h.until("everything", Duration::from_secs(90), |h| {
        h.server.message_ids(1).len() == 30 && h.server.message_ids(2).len() == 3
    })
    .await;
    // In the order they were typed, each once.
    let mut texts: Vec<String> = Vec::new();
    for f in h.server.client_frames("chat_send") {
        let p = &f["payload"];
        let text = p["content"].as_str().unwrap().to_owned();
        if p["channel_id"] == 1 && !texts.contains(&text) {
            texts.push(text);
        }
    }
    assert_eq!(texts, (0..30).map(|i| i.to_string()).collect::<Vec<_>>());
    tokio::time::sleep(Duration::from_secs(1)).await;
    h.pump();
    assert!(
        h.view.windows[&WindowKey(ch(1))]
            .iter()
            .all(|r| r.state == owncord_core::RowState::Delivered),
        "nothing was refused"
    );
    h.finish().await;
}

/// A refused send stays as a failed row; Retry sends the same message
/// again, also when pressed offline, and Delete takes the row away.
#[tokio::test(start_paused = true)]
async fn a_refused_send_is_retried_under_its_id_or_deleted() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.window(1, &[]).await;
    h.server.script(|s| s.refuse_sends = Some("SLOW_MODE"));
    let state = |h: &mut Harness, id: ClientMessageId| {
        h.pump();
        h.view.windows[&WindowKey(ch(1))]
            .iter()
            .find(|r| r.key == MessageKey::Local(id))
            .map(|r| r.state)
    };
    let failed = Some(RowState::Failed(FailReason::Refused(Some(
        WsErrorCode::SlowMode,
    ))));
    let mut ids = Vec::new();
    for text in ["again", "never mind"] {
        let ticket = h.handle.send_message(ch(1), text.to_owned()).unwrap();
        let id = ticket.result.await.unwrap().unwrap();
        h.until("refused", Duration::from_secs(5), |h| {
            state(h, id) == failed
        })
        .await;
        ids.push(id);
    }

    h.handle
        .command(SessionCommand::Discard { id: ids[1] })
        .unwrap();
    h.until("deleted", Duration::from_secs(5), |h| {
        state(h, ids[1]).is_none()
    })
    .await;

    h.server.script(|s| s.refuse_sends = None);
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    h.until("offline", Duration::from_secs(5), |h| {
        !matches!(h.state(), ConnectionState::Connected { .. })
    })
    .await;
    let (reply, retried) = tokio::sync::oneshot::channel();
    h.handle
        .command(SessionCommand::Retry { id: ids[0], reply })
        .unwrap();
    assert_eq!(retried.await.unwrap(), Ok(()));
    assert_eq!(state(&mut h, ids[0]), Some(RowState::Pending));
    h.connected().await;
    h.until("sent", Duration::from_secs(60), |h| {
        h.server.message_ids(1).len() == 1
    })
    .await;
    let sends = h.server.client_frames("chat_send");
    let last = &sends[sends.len() - 1]["payload"];
    assert_eq!(last["client_message_id"], json!(ids[0].to_string()));
    assert_eq!(last["content"], "again");
    let id = h.server.message_ids(1)[0];
    h.window(1, &[id]).await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn backoff_waits_grow_within_bounds() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    conn.fail_next_dials(6);
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), server.history());
    h.conn = Some(conn);
    h.connected().await;
    let times = h.conn().dial_times();
    assert_eq!(times.len(), 7);
    for (n, w) in times.windows(2).enumerate() {
        let gap = w[1] - w[0];
        let hi = Duration::from_secs((1u64 << n).min(30));
        assert!(gap >= Duration::from_secs(1), "wait {n} was {gap:?}");
        assert!(
            gap <= hi + Duration::from_millis(5),
            "wait {n} was {gap:?}, cap {hi:?}"
        );
    }
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn retry_now_cuts_a_backoff_wait_short() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    conn.fail_next_dials(4);
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), server.history());
    h.conn = Some(conn);
    let mut waiting = None;
    h.until("a long backoff wait", Duration::from_secs(60), |h| {
        if let ConnectionState::Reconnecting {
            failures: 3..,
            retry_at,
            can_retry_now,
            why: Some(Unreached::Down),
        } = h.state()
        {
            waiting = Some((retry_at, can_retry_now, h.conn().dials()));
        }
        waiting.is_some()
    })
    .await;
    let (retry_at, can_retry_now, dials) = waiting.unwrap();
    assert!(can_retry_now);
    let now = Instant::now().into_std();
    assert!(retry_at > now, "the countdown is ahead");
    assert!(retry_at <= now + Duration::from_secs(30), "within the cap");
    h.handle.command(SessionCommand::NetworkUp).unwrap();
    h.until("redial", Duration::from_millis(50), |h| {
        h.conn().dials() > dials
    })
    .await;
    assert!(
        Instant::now().into_std() < retry_at,
        "dialled before the wait ended"
    );
    h.connected().await;
    h.finish().await;
}

/// Coming back to the PC does not sit out a long wait.
#[tokio::test(start_paused = true)]
async fn the_users_return_cuts_a_backoff_wait_short() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    conn.fail_next_dials(4);
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), server.history());
    h.conn = Some(conn);
    let mut waiting = None;
    h.until("a long backoff wait", Duration::from_secs(60), |h| {
        if let ConnectionState::Reconnecting {
            failures: 3..,
            retry_at,
            ..
        } = h.state()
        {
            waiting = Some((retry_at, h.conn().dials()));
        }
        waiting.is_some()
    })
    .await;
    let (retry_at, dials) = waiting.unwrap();
    for away in [false, true] {
        h.handle.command(SessionCommand::Away(away)).unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(h.conn().dials(), dials, "only a return dials");
    }
    h.handle.command(SessionCommand::Away(false)).unwrap();
    h.until("redial", Duration::from_millis(50), |h| {
        h.conn().dials() > dials
    })
    .await;
    assert!(Instant::now().into_std() < retry_at);
    h.connected().await;
    h.finish().await;
}

/// A dial that takes a second.
struct SlowDial(MemConnector);

impl Connector for SlowDial {
    fn connect(
        &self,
    ) -> owncord_core::connection::BoxFuture<
        'static,
        Result<owncord_core::Socket, owncord_transport::TransportError>,
    > {
        let dial = self.0.connect();
        Box::pin(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            dial.await
        })
    }
}

/// The user comes back while a dial that is going to fail runs: the next one
/// does not wait.
#[tokio::test(start_paused = true)]
async fn a_return_during_a_dial_redials_at_once() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    conn.fail_next_dials(10);
    let dial = Arc::new(SlowDial(conn.clone()));
    let mut h = Harness::with(server.clone(), dial, server.history());
    h.conn = Some(conn);
    h.until("the fourth dial", Duration::from_secs(120), |h| {
        h.conn().dials() == 4
    })
    .await;
    for away in [true, false] {
        h.handle.command(SessionCommand::Away(away)).unwrap();
    }
    h.until("the next dial", Duration::from_secs(120), |h| {
        h.conn().dials() == 5
    })
    .await;
    let t = h.conn().dial_times();
    assert!(
        t[4] - t[3] < Duration::from_millis(1_500),
        "{:?}",
        t[4] - t[3]
    );
    h.finish().await;
}

/// A full server names its wait: the session shows it as busy, keeps to the
/// wait and counts no failure, on a first sign-in too.
#[tokio::test(start_paused = true)]
async fn a_full_server_is_busy_and_its_wait_is_kept() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    conn.refuse_next_dial_full(Duration::from_secs(30));
    let dial = Arc::new(conn.clone());
    let history = server.history();
    let mut h = Harness::with_first(server, dial, history, |_| {}, 256, true);
    h.conn = Some(conn);
    h.until("busy", Duration::from_secs(5), |h| {
        h.state() == ConnectionState::ServerBusy
    })
    .await;
    h.handle.command(SessionCommand::NetworkUp).unwrap();
    h.connected().await;
    let t = h.conn().dial_times();
    let wait = t[1] - t[0];
    assert!(
        (30..=36).contains(&wait.as_secs()),
        "waited {wait:?}, and Retry now did not cut it short"
    );
    h.finish().await;
}

/// The server replays the voice changes of a room the user cannot read last,
/// under their old `seq`: they still count, in their own order.
#[tokio::test(start_paused = true)]
async fn voice_changes_replayed_last_reach_the_roster() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let row = |user: i64| {
        serde_json::from_str::<Value>(&voice_state(user, 10)).unwrap()["payload"].clone()
    };
    h.server.broadcast("voice_state", row(2));
    let voices = |h: &mut Harness| -> Vec<i64> {
        h.pump();
        h.view.voice.iter().map(|r| r.user_id.get()).collect()
    };
    h.until("the first voice", Duration::from_secs(5), |h| {
        voices(h) == [2]
    })
    .await;
    h.server.script(|s| s.voice_replayed_last = true);
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    h.server
        .broadcast("voice_leave", json!({"channel_id": 10, "user_id": 2}));
    h.server.broadcast("voice_state", row(3));
    let missed = h.server.post(1, 3, "missed");
    h.window(1, &[missed]).await;
    h.until("the roster", Duration::from_secs(5), |h| voices(h) == [3])
        .await;
    assert_eq!(h.auths().len(), 2);
    assert_eq!(h.auths()[1]["payload"]["last_seq"], 1, "a resume");
    // An older change of the same user than the one applied is no news.
    let mut old: Value = json!({"type": "voice_leave", "seq": 2});
    old["payload"] = json!({"channel_id": 10, "user_id": 3});
    h.server.inject(&old.to_string());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(voices(&mut h), [3]);
    h.finish().await;
}

/// What the server answers to a focus or a read mark names that frame, so
/// it is never taken for the answer to a waiting voice join.
#[tokio::test(start_paused = true)]
async fn focus_and_read_marks_carry_an_id() {
    let mut h = Harness::mem_opts(server(), |p| p.thread = Some(ch(2)), 256);
    h.connected().await;
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    for kind in ["channel_focus", "thread_focus", "mark_read"] {
        h.until(kind, Duration::from_secs(10), |h| {
            !h.server.client_frames(kind).is_empty()
        })
        .await;
        assert!(h.server.client_frames(kind)[0]["id"].is_string(), "{kind}");
    }
    h.finish().await;
}

/// A server with very many members: its `ready` is over the cap of every
/// other frame.
#[tokio::test]
async fn a_large_ready_signs_in_over_tls() {
    let s = server();
    let pad = "x".repeat(owncord_proto::MAX_WS_MESSAGE_BYTES);
    s.script(|s| {
        s.ready_patches.push_back(json!({ "pad": pad }));
        s.patches_are_wrong = true;
    });
    let fake = TlsFake::start(s).await.unwrap();
    let a = fake.server.post(1, 2, "over tls");
    let (transport, _pins) = fake.transport(&fake.fingerprint()).unwrap();
    let mut h = Harness::with(
        fake.server.clone(),
        Arc::new(TransportConnector::new(transport)),
        fake.server.history(),
    );
    h.connected().await;
    h.window(1, &[a]).await;
    assert_eq!(h.auths().len(), 1);
    h.finish().await;
}

/// Edge case 1: the network drops in the middle of a resume replay. The
/// client retries with backoff and resumes from the applied watermark; the
/// list shows no gap and no duplicate.
#[tokio::test(start_paused = true)]
async fn edge_case_1_network_drop_mid_resume() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let mut all = Vec::new();
    for i in 0..20 {
        all.push(h.server.post(1, 2, &format!("before {i}")));
    }
    h.window(1, &all).await;

    // Offline: 150 messages arrive meanwhile.
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    for i in 0..150 {
        all.push(h.server.post(1, 2, &format!("while away {i}")));
    }
    // The next connection drops after auth_ok and 60 replayed frames, and
    // the dial after that fails once more.
    h.server.script(|s| s.cut_after_frames = Some(61));
    h.until("first resume", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.until("cut mid-replay", Duration::from_secs(60), |h| {
        h.conn().dials() >= 3
    })
    .await;
    h.conn().fail_next_dials(1);
    h.until("second resume", Duration::from_secs(120), |h| {
        h.auths().len() >= 3
    })
    .await;
    h.connected().await;
    h.window(1, &all).await;

    let auths = h.auths();
    let first = auths[1]["payload"]["last_seq"].as_u64().unwrap();
    let second = auths[2]["payload"]["last_seq"].as_u64().unwrap();
    assert!(
        second > first,
        "the second resume starts after what was applied"
    );
    assert!(
        second < h.server.seq(),
        "the cut came before the replay ended"
    );
    let ids = h.ids(1);
    assert_strictly_increasing(&ids);
    assert_eq!(ids, h.server.message_ids(1));
    // Backoff was used between the failed dial and the retry.
    let times = h.conn().dial_times();
    assert!(
        times
            .windows(2)
            .any(|w| w[1] - w[0] >= Duration::from_secs(1))
    );
    h.finish().await;
}

const DM: i64 = 50;

/// A DM open before the first connection is fetched once signed in.
#[tokio::test(start_paused = true)]
async fn a_dm_open_at_sign_in_is_fetched() {
    let server = server();
    let a = server.post(DM, 2, "earlier");
    let b = server.post(DM, 2, "later");
    let mut h = Harness::mem_opts(server, |p| p.open_dm = Some(ch(DM)), 256);
    h.connected().await;
    h.window(DM, &[a, b]).await;
    h.finish().await;
}

/// An open DM is fetched again after a full resync: nothing was replayed,
/// so messages sent while the socket was down come from history.
#[tokio::test(start_paused = true)]
async fn an_open_dm_is_refetched_after_a_full_resync() {
    let server = server();
    let a = server.post(DM, 2, "before");
    let mut h = Harness::mem_opts(server, |p| p.open_dm = Some(ch(DM)), 256);
    h.connected().await;
    h.window(DM, &[a]).await;
    h.conn().fail_next_dials(1);
    h.server.script(|s| s.force_full = true);
    h.server.cut_all();
    let b = h.server.post(DM, 2, "while away");
    h.until("second auth", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    h.window(DM, &[a, b]).await;
    h.finish().await;
}

/// More was missed than one revalidation reads (latest page plus five
/// `after` pages): the window shows the newest page alone, without a hole.
#[tokio::test(start_paused = true)]
async fn a_revalidation_gap_beyond_the_page_cap_replaces_the_window() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let mut before = Vec::new();
    for i in 0..10 {
        before.push(h.server.post(1, 2, &format!("before {i}")));
    }
    h.window(1, &before).await;
    h.conn().fail_next_dials(1);
    h.server.script(|s| s.force_full = true);
    h.server.cut_all();
    for i in 0..700 {
        h.server.post(1, 2, &format!("while away {i}"));
    }
    h.until("second auth", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    let all = h.server.message_ids(1);
    let newest = all[all.len() - owncord_testserver::HISTORY_PAGE..].to_vec();
    h.window(1, &newest).await;
    h.finish().await;
}

/// History whose replies wait while the gate is closed. The page is read
/// when the fetch starts, so it shows the store as it was then.
struct HeldHistory {
    inner: Arc<dyn HistorySource>,
    open: watch::Sender<bool>,
    held: Arc<std::sync::atomic::AtomicUsize>,
    /// Held replies dropped before they were released (the fetch was
    /// stopped).
    abandoned: Arc<std::sync::atomic::AtomicUsize>,
    /// The next this many fetches fail with HTTP `fail_status`.
    fail_next: Arc<std::sync::atomic::AtomicUsize>,
    fail_status: Arc<std::sync::atomic::AtomicU16>,
    /// Fetches started.
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

/// Counts a held reply dropped before its release.
struct Abandon(Option<Arc<std::sync::atomic::AtomicUsize>>);

impl Drop for Abandon {
    fn drop(&mut self) {
        if let Some(n) = self.0.take() {
            n.fetch_add(1, Ordering::SeqCst);
        }
    }
}

impl HeldHistory {
    fn new(inner: Arc<dyn HistorySource>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            open: watch::Sender::new(true),
            held: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            abandoned: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            fail_next: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            fail_status: Arc::new(std::sync::atomic::AtomicU16::new(503)),
            calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        })
    }

    fn held(&self) -> usize {
        self.held.load(Ordering::SeqCst)
    }
}

impl HistorySource for HeldHistory {
    fn fetch(
        &self,
        channel: ChannelId,
        query: owncord_core::HistoryQuery,
    ) -> owncord_core::connection::BoxFuture<
        'static,
        Result<owncord_proto::payloads::MessagePage, owncord_core::ApiError>,
    > {
        let read = self.inner.fetch(channel, query);
        let mut open = self.open.subscribe();
        let held = Arc::clone(&self.held);
        let abandoned = Arc::clone(&self.abandoned);
        self.calls.fetch_add(1, Ordering::SeqCst);
        let fail = self
            .fail_next
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok();
        let status = self.fail_status.load(Ordering::SeqCst);
        Box::pin(async move {
            if fail {
                return Err(owncord_core::ApiError::Transport(
                    owncord_transport::TransportError::Http {
                        status,
                        api_code: None,
                    },
                ));
            }
            let page = read.await;
            if !*open.borrow_and_update() {
                held.fetch_add(1, Ordering::SeqCst);
                let mut guard = Abandon(Some(abandoned));
                let _ = open.wait_for(|o| *o).await;
                guard.0 = None;
            }
            page
        })
    }
    fn around(
        &self,
        channel: ChannelId,
        message: owncord_proto::MessageId,
    ) -> owncord_core::connection::BoxFuture<
        'static,
        Result<owncord_proto::payloads::AroundPage, owncord_core::ApiError>,
    > {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.around(channel, message)
    }
}

/// A message delivered live while a revalidation that cannot close its gap
/// is in flight stays in the window next to the newest page.
#[tokio::test(start_paused = true)]
async fn a_live_message_during_a_gap_fetch_stays_in_the_window() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    let history = HeldHistory::new(server.history());
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), history.clone());
    h.conn = Some(conn);
    h.connected().await;
    let mut before = Vec::new();
    for i in 0..10 {
        before.push(h.server.post(1, 2, &format!("before {i}")));
    }
    h.window(1, &before).await;
    h.conn().fail_next_dials(1);
    h.server.script(|s| s.force_full = true);
    h.server.cut_all();
    for i in 0..700 {
        h.server.post(1, 2, &format!("while away {i}"));
    }
    let newest_page = {
        let all = h.server.message_ids(1);
        all[all.len() - owncord_testserver::HISTORY_PAGE..].to_vec()
    };
    history.open.send_replace(false);
    h.until("second auth", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    h.until("fetch held", Duration::from_secs(60), |_| {
        history.held() >= 1
    })
    .await;
    // Delivered live while the newest page waits.
    let live = h.server.post(1, 2, "live");
    h.until("live row shown", Duration::from_secs(60), |h| {
        h.ids(1).last() == Some(&live)
    })
    .await;
    history.open.send_replace(true);
    let mut want = newest_page;
    want.push(live);
    h.window(1, &want).await;
    h.finish().await;
}

/// A newer revalidation of a window stops the one still running for it.
#[tokio::test(start_paused = true)]
async fn a_newer_fetch_of_a_window_stops_the_older_one() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    let history = HeldHistory::new(server.history());
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), history.clone());
    h.conn = Some(conn);
    h.connected().await;
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    history.open.send_replace(false);
    for n in 2..=3 {
        h.conn().fail_next_dials(1);
        h.server.script(|s| s.force_full = true);
        h.server.cut_all();
        h.until("next auth", Duration::from_secs(60), |h| {
            h.auths().len() >= n
        })
        .await;
        h.connected().await;
        h.until("fetch held", Duration::from_secs(60), |_| {
            history.held() >= n - 1
        })
        .await;
    }
    h.until("older fetch stopped", Duration::from_secs(5), |_| {
        history.abandoned.load(Ordering::SeqCst) >= 1
    })
    .await;
    history.open.send_replace(true);
    h.window(1, &[a]).await;
    h.finish().await;
}

/// A focused channel is read once more; one left before then is not.
#[tokio::test(start_paused = true)]
async fn only_the_channel_still_on_screen_is_read_again() {
    let server = server();
    let a = server.post(1, 2, "a");
    let b = server.post(2, 2, "b");
    let conn = MemConnector::new(server.clone());
    let history = HeldHistory::new(server.history());
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), history.clone());
    h.conn = Some(conn);
    h.connected().await;
    h.window(1, &[a]).await;
    h.panes.send_modify(|p| p.main_channel = Some(ch(2)));
    h.window(2, &[b]).await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(history.calls.load(Ordering::SeqCst), 3);
    h.finish().await;
}

/// A revalidation that fails is tried again after a short wait, without
/// waiting for the next connection.
#[tokio::test(start_paused = true)]
async fn a_failed_fetch_is_retried() {
    let server = server();
    let a = server.post(1, 2, "a");
    let conn = MemConnector::new(server.clone());
    let history = HeldHistory::new(server.history());
    history.fail_next.store(2, Ordering::SeqCst);
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), history.clone());
    h.conn = Some(conn);
    h.connected().await;
    h.until("window rows", Duration::from_secs(30), |h| h.ids(1) == [a])
        .await;
    assert_eq!(h.auths().len(), 1, "no reconnect was needed");
    h.finish().await;
}

/// Every try to bring an open DM up to date failed: it is read again while
/// it stays on screen, and at once after a reconnect that replays events,
/// which leaves other DMs alone.
#[tokio::test(start_paused = true)]
async fn an_open_dm_left_behind_is_read_again() {
    for reconnect in [false, true] {
        let server = server();
        let a = server.post(DM, 2, "before");
        let conn = MemConnector::new(server.clone());
        let history = HeldHistory::new(server.history());
        let panes = |p: &mut VisiblePanes| p.open_dm = Some(ch(DM));
        let source = Arc::new(conn.clone());
        let mut h = Harness::with_opts(server, source, history.clone(), panes, 256);
        h.conn = Some(conn);
        h.connected().await;
        h.window(DM, &[a]).await;

        h.conn().fail_next_dials(1);
        h.server.script(|s| s.force_full = true);
        h.server.cut_all();
        let b = h.server.post(DM, 2, "while away");
        history.fail_next.store(1000, Ordering::SeqCst);
        h.until("second auth", Duration::from_secs(60), |h| {
            h.auths().len() >= 2
        })
        .await;
        h.connected().await;
        tokio::time::sleep(Duration::from_secs(20)).await;
        assert_eq!(h.ids(DM), [a], "nothing could be read");
        history.fail_next.store(0, Ordering::SeqCst);
        let start = Instant::now();
        if reconnect {
            h.server.cut_all();
        }
        h.window(DM, &[a, b]).await;
        assert_eq!(start.elapsed() < Duration::from_secs(10), reconnect);
        assert_eq!(h.auths().len(), if reconnect { 3 } else { 2 });
        h.finish().await;
    }
}

/// A revalidation refused with a 4xx (here a deleted channel) is not tried
/// again by itself: the window says so, and is read when the reader asks
/// again or on the next connection.
#[tokio::test(start_paused = true)]
async fn a_refused_fetch_is_not_retried() {
    let server = server();
    let a = server.post(1, 2, "a");
    let conn = MemConnector::new(server.clone());
    let history = HeldHistory::new(server.history());
    history.fail_status.store(404, Ordering::SeqCst);
    history.fail_next.store(1, Ordering::SeqCst);
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), history.clone());
    h.conn = Some(conn);
    h.connected().await;
    h.until("fetch refused", Duration::from_secs(30), |_| {
        history.fail_next.load(Ordering::SeqCst) == 0
    })
    .await;
    let calls = history.calls.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(history.calls.load(Ordering::SeqCst), calls, "no retry");
    assert!(h.ids(1).is_empty());
    let window = WindowKey(ch(1));
    assert_eq!(h.view.history[&window].0, HistoryEdge::Failed);
    // The reader asks again: the newest page is read, not an older one.
    h.handle
        .command(SessionCommand::LoadOlder { window })
        .unwrap();
    h.window(1, &[a]).await;
    assert_eq!(h.view.history[&window].0, HistoryEdge::End);
    h.finish().await;
}

/// A resume answered from the buffer leaves `full_state` owed: the next
/// auth asks again until a full resync answers it.
#[tokio::test(start_paused = true)]
async fn full_state_stays_owed_until_a_full_resync() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.server.script(|s| s.ignore_full_state = true);
    h.server
        .broadcast_wrong("chat_message", json!({"id": "not a number"}));
    h.until("first resync", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    assert_eq!(h.auths()[1]["payload"]["full_state"], true);
    h.server.cut_all();
    h.until("second resync", Duration::from_secs(60), |h| {
        h.auths().len() >= 3
    })
    .await;
    h.connected().await;
    assert_eq!(h.auths()[2]["payload"]["full_state"], true, "still owed");
    h.server.cut_all();
    h.until("third resync", Duration::from_secs(60), |h| {
        h.auths().len() >= 4
    })
    .await;
    assert_ne!(h.auths()[3]["payload"]["full_state"], true, "settled");
    h.finish().await;
}

/// The voice queue is full when the `voice_token` arrives: the token waits
/// for room (behind a roster resync) instead of being dropped.
#[tokio::test(start_paused = true)]
async fn a_voice_token_waits_for_room_in_a_full_voice_queue() {
    let mut h = Harness::mem_opts(server(), |_| {}, 1);
    h.connected().await;
    // `ready` filled the queue; nobody reads it while the join is answered.
    h.handle
        .command(SessionCommand::VoiceJoin {
            request: owncord_core::new_request_id(),
            channel: ch(10),
            user_initiated: true,
            password: None,
        })
        .unwrap();
    h.until("joined", Duration::from_secs(5), |h| {
        h.server.call_of_token(TOKEN) == Some(10)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut got = Vec::new();
    while got.len() < 4 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        let token = matches!(sig, VoiceSignal::Token { .. });
        got.push(format!("{sig:?}"));
        if token {
            break;
        }
    }
    assert!(
        got.last().is_some_and(|s| s.starts_with("Token")),
        "the token arrived: {got:?}"
    );
    assert!(h.handle.counters().voice_dropped.load(Ordering::SeqCst) >= 1);
    h.finish().await;
}

/// A member's own ring reaches the voice side; while the queue is full it
/// is dropped, and nothing is rebuilt for it.
#[tokio::test(start_paused = true)]
async fn a_peers_ring_is_passed_on_or_dropped_never_rebuilt() {
    let mut h = Harness::mem_opts(server(), |_| {}, 1);
    h.connected().await;
    let ring = |h: &Harness, speaking: serde_json::Value| {
        h.server.inject(
            &json!({"type": "voice_speaking", "payload": {"user_id": 5, "speaking": speaking}})
                .to_string(),
        );
    };
    let dropped = |h: &Harness| h.handle.counters().voice_dropped.load(Ordering::SeqCst);
    // `ready` filled the queue.
    for _ in 0..20 {
        ring(&h, json!(true));
    }
    h.until("dropped", Duration::from_secs(5), |h| dropped(h) >= 20)
        .await;
    while let Ok(sig) = tokio::time::timeout(Duration::from_secs(1), h.voice.recv()).await {
        assert!(
            matches!(
                sig,
                Some(VoiceSignal::Ready { .. } | VoiceSignal::Resumed { .. })
            ),
            "{sig:?}"
        );
    }
    ring(&h, json!(null));
    let next = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
        .await
        .expect("a voice signal")
        .unwrap();
    assert!(
        matches!(next, VoiceSignal::Speaking { user, speaking: None } if user.get() == 5),
        "no resync before it: {next:?}"
    );
    h.finish().await;
}

/// More call signals arrive than the session can park while the voice queue
/// is full: the resync that follows says signals were lost, so the call
/// state is reconciled against the roster.
#[tokio::test(start_paused = true)]
async fn a_resync_after_dropped_call_signals_says_so() {
    let mut h = Harness::mem_opts(server(), |_| {}, 1);
    h.connected().await;
    // `ready` filled the queue; nobody reads it while the moves arrive.
    for to in 0..20 {
        h.server.inject(
            &json!({"type": "voice_moved", "payload": {"to_channel_id": 100 + to}}).to_string(),
        );
    }
    h.until("moves applied", Duration::from_secs(5), |h| {
        h.handle.counters().voice_dropped.load(Ordering::SeqCst) >= 4
    })
    .await;
    let mut resync = None;
    for _ in 0..40 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        if let VoiceSignal::Resync { lost, .. } = sig {
            resync = Some(lost);
            break;
        }
    }
    assert_eq!(resync, Some(true));
    h.finish().await;
}

/// `Close` reaches the task even when the command queue is full, so the
/// session still closes gracefully.
#[tokio::test(start_paused = true)]
async fn finish_closes_gracefully_with_a_full_command_queue() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let session = h.session.take().unwrap();
    session.begin_teardown();
    // The task does not run until this test awaits: fill its queue.
    while h.handle.command(SessionCommand::NetworkUp).is_ok() {}
    let exit = session.finish(Duration::from_secs(2)).await;
    assert!(!exit.aborted, "closed gracefully");
    assert!(matches!(h.state(), ConnectionState::Closed));
}

/// Past the graceful deadline the session aborts and joins its reader and
/// writer before `finish` returns, and still reports what it owes.
#[tokio::test(start_paused = true)]
async fn a_session_past_its_deadline_joins_its_tasks() {
    let mut h = Harness::mem(server());
    h.connected().await;
    assert_eq!(h.conn().open_halves(), 2);
    // The writer hangs: the leave is never written, nor the close frame.
    h.conn().stall_writes(true);
    let (reply, _outcome) = tokio::sync::oneshot::channel();
    h.handle
        .command(SessionCommand::VoiceLeave { reply })
        .unwrap();
    let session = h.session.take().unwrap();
    let exit = session.finish(Duration::from_millis(100)).await;
    assert!(exit.aborted);
    assert!(exit.leave_owed, "reported by the task after the kill");
    assert_eq!(h.conn().open_halves(), 0, "reader and writer were joined");
}

/// A `voice_leave` queued to a writer that never writes it is not `Sent`:
/// it stays owed.
#[tokio::test(start_paused = true)]
async fn a_leave_the_writer_never_wrote_stays_owed() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.conn().stall_writes(true);
    let (reply, outcome) = tokio::sync::oneshot::channel();
    h.handle
        .command(SessionCommand::VoiceLeave { reply })
        .unwrap();
    let session = h.session.take().unwrap();
    let exit = session.finish(Duration::from_millis(500)).await;
    assert!(exit.leave_owed, "the leave is still owed");
    assert!(
        !matches!(outcome.await, Ok(owncord_core::LeaveOutcome::Sent)),
        "never reported as sent"
    );
}

/// The panes sender going away leaves the last panes in effect; the
/// session keeps running (heartbeats still go out).
#[tokio::test(start_paused = true)]
async fn a_closed_panes_watch_does_not_stop_the_session() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let (unused, _) = watch::channel(VisiblePanes::default());
    drop(std::mem::replace(&mut h.panes, unused));
    let pings = h.server.client_frames("ping").len();
    h.until("heartbeats", Duration::from_secs(120), |h| {
        h.server.client_frames("ping").len() >= pings + 2
    })
    .await;
    let m = h.server.post(1, 2, "still live");
    h.window(1, &[m]).await;
    h.finish().await;
}

/// While the session waits for the user to confirm a changed
/// certificate, a resync waiting for room in the voice queue is sent as
/// soon as there is room, with no other command to wake the session.
#[tokio::test]
async fn a_waiting_resync_is_sent_while_paused_for_a_certificate() {
    let fake = TlsFake::start(server()).await.unwrap();
    let (transport, _pins) = fake
        .transport(&owncord_transport::fingerprint_hex(
            b"a different certificate",
        ))
        .unwrap();
    let mut h = Harness::with_opts(
        fake.server.clone(),
        Arc::new(TransportConnector::new(transport)),
        fake.server.history(),
        |_| {},
        1,
    );
    h.until("paused", Duration::from_secs(10), |h| {
        matches!(h.state(), ConnectionState::Paused(_))
    })
    .await;
    // The first fills the queue; the second waits for room.
    h.handle.command(SessionCommand::VoiceResync).unwrap();
    h.handle.command(SessionCommand::VoiceResync).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    for n in 0..2 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .unwrap_or_else(|_| panic!("resync {n}"))
            .unwrap();
        assert!(matches!(sig, VoiceSignal::Resync { .. }), "{sig:?}");
    }
    h.finish().await;
}

/// The real transport: TLS with a pinned rcgen certificate, then a pin
/// change pauses the session until the user confirms.
#[tokio::test]
async fn real_tls_connect_and_pin_change_pause() {
    let fake = TlsFake::start(server()).await.unwrap();
    let a = fake.server.post(1, 2, "over tls");
    let (transport, _pins) = fake.transport(&fake.fingerprint()).unwrap();
    let mut h = Harness::with(
        fake.server.clone(),
        Arc::new(TransportConnector::new(transport)),
        fake.server.history(),
    );
    h.connected().await;
    h.window(1, &[a]).await;
    let b = fake.server.post(1, 2, "live");
    h.window(1, &[a, b]).await;
    h.finish().await;

    // A different pin: the handshake is refused before any byte and the
    // session pauses for the user's decision.
    let (transport, pins) = fake
        .transport(&owncord_transport::fingerprint_hex(
            b"a different certificate",
        ))
        .unwrap();
    let mut h = Harness::with(
        fake.server.clone(),
        Arc::new(TransportConnector::new(transport)),
        fake.server.history(),
    );
    h.until("paused", Duration::from_secs(10), |h| {
        matches!(h.state(), ConnectionState::Paused(_))
    })
    .await;
    let ConnectionState::Paused(pending) = h.state() else {
        unreachable!()
    };
    assert_eq!(pending.fingerprint(), fake.fingerprint());
    pins.confirm(&pending).unwrap();
    h.handle.command(SessionCommand::ResumeAfterCert).unwrap();
    h.connected().await;
    h.finish().await;
}

fn voice_state(user: i64, channel: i64) -> String {
    json!({"type": "voice_state", "payload": {
        "channel_id": channel, "user_id": user, "username": format!("u{user}"),
        "muted": false, "deafened": false, "camera": false, "screenshare": false,
        "server_muted": false, "server_deafened": false,
    }})
    .to_string()
}

/// A `voice_state` that takes another user to a new channel also says they
/// left the old one; the user's own move does not.
#[tokio::test(start_paused = true)]
async fn a_voice_state_that_moves_someone_else_signals_the_leave() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.server.inject(&voice_state(ME, 10));
    h.server.inject(&voice_state(2, 10));
    h.server.inject(&voice_state(ME, 11));
    h.server.inject(&voice_state(2, 12));
    let mut seen = Vec::new();
    while seen.len() < 5 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        match sig {
            VoiceSignal::State(row) => {
                seen.push(("state", row.user_id.get(), row.channel_id.get()));
            }
            VoiceSignal::Left { channel, user } => {
                seen.push(("left", user.get(), channel.get()));
            }
            _ => {}
        }
    }
    assert_eq!(
        seen,
        [
            ("state", ME, 10),
            ("state", 2, 10),
            ("state", ME, 11),
            ("left", 2, 10),
            ("state", 2, 12),
        ]
    );
    h.finish().await;
}

fn announce(user: i64, key: &str) -> String {
    json!({"type": "voice_e2ee_announce", "payload": {
        "user_id": user, "public_key": key, "signature": "c2ln", "key_slots": true,
    }})
    .to_string()
}

/// The voice queue overflows while peers announce: the resync that follows
/// carries the latest announce of each peer in this user's channel, so no
/// peer key is lost. Announces from another channel and over the server's
/// limits are not kept.
#[tokio::test(start_paused = true)]
async fn a_resync_carries_the_latest_announce_of_each_peer() {
    let mut h = Harness::mem_opts(server(), |_| {}, 1);
    h.connected().await;
    // `ready` filled the queue; nobody reads it while these arrive.
    h.server.inject(&voice_state(ME, 10));
    h.server.inject(&voice_state(2, 10));
    h.server.inject(&voice_state(3, 11));
    h.server.inject(&announce(2, "b2xk"));
    h.server.inject(&announce(3, "b3RoZXI="));
    h.server.inject(&announce(2, "bmV3"));
    h.server.inject(&announce(2, &"A".repeat(129)));
    h.until("frames applied", Duration::from_secs(5), |h| {
        h.handle
            .counters()
            .voice_frames_refused
            .load(Ordering::SeqCst)
            == 1
    })
    .await;
    let mut announces = None;
    for _ in 0..40 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        if let VoiceSignal::Resync { announces: a, .. } = sig {
            announces = Some(a);
            break;
        }
    }
    let announces = announces.expect("a resync");
    let keys: Vec<(i64, &str)> = announces
        .iter()
        .map(|a| (a.user_id.get(), a.public_key.as_str()))
        .collect();
    assert_eq!(keys, vec![(2, "bmV3")]);
    h.finish().await;
}

/// A peer's announce without its own identity key carries the member's
/// published key (the protocol's verify rule), live and in a resync; a key
/// the announce carries is never replaced, and a member with none leaves
/// the announce as it came.
#[tokio::test(start_paused = true)]
async fn an_announce_without_an_identity_key_gets_the_members_key() {
    let mut h = Harness::mem(server());
    h.connected().await;
    for (id, key) in [
        (2, Some("bWVtYmVyMg==")),
        (3, Some("bWVtYmVyMw==")),
        (4, None),
    ] {
        let mut user = json!({"id": id, "username": format!("u{id}"), "role_ids": []});
        if let Some(k) = key {
            user["identity_public_key"] = json!(k);
        }
        h.server
            .broadcast("member_join", json!({"user": user, "status": "online"}));
    }
    h.server.inject(&voice_state(ME, 10));
    for id in [2, 3, 4] {
        h.server.inject(&voice_state(id, 10));
    }
    h.server.inject(&announce(2, "a2V5Mg=="));
    h.server.inject(
        &json!({"type": "voice_e2ee_announce", "payload": {
            "user_id": 3, "public_key": "a2V5Mw==", "signature": "c2ln",
            "identity_public_key": "b3du",
        }})
        .to_string(),
    );
    h.server.inject(&announce(4, "a2V5NA=="));
    let mut live = Vec::new();
    while live.len() < 3 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        if let VoiceSignal::Announce(a) = sig {
            live.push((a.user_id.get(), a.identity_public_key.clone()));
        }
    }
    let want = vec![
        (2, Some("bWVtYmVyMg==".to_owned())),
        (3, Some("b3du".to_owned())),
        (4, None),
    ];
    assert_eq!(live, want);
    h.handle.command(SessionCommand::VoiceResync).unwrap();
    let resync = loop {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        if let VoiceSignal::Resync {
            announces, lost, ..
        } = sig
        {
            assert!(!lost, "an asked-for resync is not lossy");
            break announces;
        }
    };
    let keys: Vec<_> = resync
        .iter()
        .map(|a| (a.user_id.get(), a.identity_public_key.clone()))
        .collect();
    assert_eq!(keys, want);
    h.finish().await;
}

async fn next_announce(h: &mut Harness) -> (i64, Option<String>) {
    loop {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        if let VoiceSignal::Announce(a) = sig {
            return (a.user_id.get(), a.identity_public_key.clone());
        }
    }
}

fn user_update(id: i64, key: &str) -> serde_json::Value {
    json!({"user_id": id, "username": format!("u{id}"), "identity_public_key": key})
}

/// A member's published identity key that changes after their announce
/// came is signalled again with that announce: a key published after a
/// keyless announce, and a new key replacing the one filled in. An
/// announce carrying its own key is not signalled again.
#[tokio::test(start_paused = true)]
async fn a_members_new_identity_key_is_signalled_with_their_announce() {
    let mut h = Harness::mem(server());
    h.connected().await;
    for id in [2, 3] {
        h.server.broadcast(
            "member_join",
            json!({"user": {"id": id, "username": format!("u{id}"), "role_ids": []},
                   "status": "online"}),
        );
    }
    h.server.inject(&voice_state(ME, 10));
    h.server.inject(&voice_state(2, 10));
    h.server.inject(&voice_state(3, 10));
    h.server.inject(&announce(2, "a2V5Mg=="));
    h.server.inject(
        &json!({"type": "voice_e2ee_announce", "payload": {
            "user_id": 3, "public_key": "a2V5Mw==", "signature": "c2ln",
            "identity_public_key": "b3du",
        }})
        .to_string(),
    );
    assert_eq!(next_announce(&mut h).await, (2, None));
    assert_eq!(next_announce(&mut h).await, (3, Some("b3du".to_owned())));
    // The key is published after the announce.
    h.server
        .broadcast("user_update", user_update(3, "bmV3Mw=="));
    h.server
        .broadcast("user_update", user_update(2, "Zmlyc3Q="));
    assert_eq!(
        next_announce(&mut h).await,
        (2, Some("Zmlyc3Q=".to_owned()))
    );
    // A new key replaces the one filled in.
    h.server
        .broadcast("user_update", user_update(2, "c2Vjb25k"));
    assert_eq!(
        next_announce(&mut h).await,
        (2, Some("c2Vjb25k".to_owned()))
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    while let Ok(sig) = h.voice.try_recv() {
        assert!(
            !matches!(sig, VoiceSignal::Announce(_)),
            "nothing else is signalled again: {sig:?}"
        );
    }
    h.finish().await;
}

/// The `voice_roster` of a join is applied as every state, every key, then
/// every watch set; a key for a member of the roster is signalled after that
/// member's state.
#[tokio::test(start_paused = true)]
async fn a_voice_roster_frame_signals_states_keys_then_watch_sets() {
    let mut h = Harness::mem(server());
    h.connected().await;
    while h.voice.try_recv().is_ok() {}
    h.handle
        .command(SessionCommand::VoiceJoin {
            request: owncord_core::new_request_id(),
            channel: ch(10),
            user_initiated: true,
            password: None,
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    h.server.inject(
        &json!({"type": "voice_roster", "payload": {
            "channel_id": 10,
            "states": [
                {"channel_id": 10, "user_id": 2, "username": "b", "muted": false,
                 "deafened": false, "camera": false, "screenshare": false,
                 "server_muted": false, "server_deafened": false}
            ],
            "keys": [{"user_id": 2, "public_key": "a2V5", "signature": "c2ln"}],
            "watching": [{"user_id": 2, "user_ids": [5]}],
        }})
        .to_string(),
    );
    let mut got = Vec::new();
    while got.len() < 5 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .expect("a voice signal")
            .unwrap();
        got.push(match sig {
            VoiceSignal::Token { .. } => "token".to_owned(),
            VoiceSignal::State(r) => format!("state {}", r.user_id.get()),
            VoiceSignal::Announce(a) => format!("key {}", a.user_id.get()),
            VoiceSignal::Watching(w) => format!("watching {}", watched(&w)),
            other => format!("{other:?}"),
        });
    }
    assert_eq!(
        got,
        ["token", "state 7", "state 2", "key 2", "watching 2:[5]"]
    );
    h.finish().await;
}

/// Watch sets as `who:[screens]`, with `+music` for a listener.
fn watched(sets: &[VoiceWatching]) -> String {
    let set = |w: &VoiceWatching| {
        let screens: Vec<_> = w.user_ids.iter().map(|u| u.get()).collect();
        let music = w.music_id.map(|u| format!("+{}", u.get()));
        format!(
            "{}:{screens:?}{}",
            w.user_id.get(),
            music.unwrap_or_default()
        )
    };
    sets.iter().map(set).collect::<Vec<_>>().join(" ")
}

/// Who watches and listens follows the frames of this user's own channel,
/// each change once; who leaves is out of it, and a resume starts over.
#[tokio::test(start_paused = true)]
async fn who_watches_and_listens_follows_the_channel() {
    async fn sets(h: &mut Harness) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(Some(sig)) = tokio::time::timeout(Duration::from_secs(1), h.voice.recv()).await
        {
            if let VoiceSignal::Watching(w) = sig {
                out.push(watched(&w));
            }
        }
        out
    }
    let watching =
        |payload: Value| json!({"type": "voice_watching", "payload": payload}).to_string();
    let mut h = Harness::mem(server());
    h.connected().await;
    for (user, channel) in [(ME, 10), (2, 10), (3, 10), (4, 11)] {
        let state: Value = serde_json::from_str(&voice_state(user, channel)).unwrap();
        h.server.broadcast("voice_state", state["payload"].clone());
    }
    assert_eq!(sets(&mut h).await, [""; 0]);
    h.server
        .inject(&watching(json!({"user_id": 2, "user_ids": [ME]})));
    h.server
        .inject(&watching(json!({"user_id": 2, "user_ids": [ME]})));
    h.server.inject(&watching(
        json!({"user_id": 3, "user_ids": [], "music_id": ME}),
    ));
    h.server
        .inject(&watching(json!({"user_id": 4, "user_ids": [ME]})));
    h.server
        .inject(&watching(json!({"user_id": ME, "user_ids": [2]})));
    assert_eq!(sets(&mut h).await, ["2:[7]", "2:[7] 3:[]+7"]);
    h.server
        .inject(&watching(json!({"user_id": 3, "user_ids": []})));
    assert_eq!(sets(&mut h).await, ["2:[7]"]);
    h.server.inject(
        &json!({"type": "voice_leave", "payload": {"channel_id": 10, "user_id": 2}}).to_string(),
    );
    assert_eq!(sets(&mut h).await, [""]);

    h.server
        .inject(&watching(json!({"user_id": 3, "user_ids": [ME]})));
    assert_eq!(sets(&mut h).await, ["3:[7]"]);
    h.server.cut_all();
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_ne!(h.auths()[1]["payload"]["last_seq"], 0, "a resume");
    assert_eq!(sets(&mut h).await, [""]);
    // The roster after it names who still does.
    h.server.inject(
        &json!({"type": "voice_roster", "payload": {
            "channel_id": 10, "states": [], "keys": [],
            "watching": [{"user_id": 3, "user_ids": [ME]}],
        }})
        .to_string(),
    );
    assert_eq!(sets(&mut h).await, ["3:[7]"]);
    h.finish().await;
}

/// A call frame is written to the open socket as it comes, with no other
/// command before it; with the socket down it is dropped and counted,
/// never queued.
#[tokio::test(start_paused = true)]
async fn call_frames_are_written_only_to_an_open_socket() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let speak = || {
        SessionCommand::VoiceFrame(VoiceFrame::Speak(VoiceSpeak {
            speaking: Some(true),
        }))
    };
    h.handle.command(speak()).unwrap();
    h.until("written", Duration::from_secs(5), |h| {
        h.server.client_frames_of(TOKEN, "voice_speak").len() == 1
    })
    .await;
    assert_eq!(
        h.server.client_frames_of(TOKEN, "voice_speak")[0]["payload"],
        json!({"speaking": true})
    );
    h.conn().fail_next_dials(1000);
    h.server.cut_all();
    h.until("offline", Duration::from_secs(5), |h| {
        !matches!(h.state(), ConnectionState::Connected { .. })
    })
    .await;
    h.handle.command(speak()).unwrap();
    h.until("dropped", Duration::from_secs(5), |h| {
        h.handle
            .counters()
            .voice_frames_unsent
            .load(Ordering::SeqCst)
            == 1
    })
    .await;
    assert_eq!(h.server.client_frames_of(TOKEN, "voice_speak").len(), 1);
    h.finish().await;
}

/// The voice queue is full when a join is answered: the `voice_token` is
/// parked and the peers' states and keys that follow are dropped. A resync
/// carrying them comes after the token, so the call it makes gets its keys.
#[tokio::test(start_paused = true)]
async fn keys_dropped_behind_a_parked_token_follow_it() {
    let mut h = Harness::mem_opts(server(), |_| {}, 1);
    h.connected().await;
    // `ready` filled the queue; nobody reads it while these arrive.
    h.server.inject(
        &json!({"type": "voice_token", "payload": {
            "channel_id": 10, "token": "t", "url": "/livekit", "is_key_holder": false,
        }})
        .to_string(),
    );
    h.server.inject(&voice_state(ME, 10));
    h.server.inject(&voice_state(2, 10));
    h.server.inject(&announce(2, "a2V5"));
    h.until("frames applied", Duration::from_secs(5), |h| {
        h.handle.counters().voice_dropped.load(Ordering::SeqCst) >= 3
    })
    .await;
    let mut order = Vec::new();
    for _ in 0..10 {
        let Ok(Some(sig)) = tokio::time::timeout(Duration::from_secs(1), h.voice.recv()).await
        else {
            break;
        };
        order.push(match sig {
            VoiceSignal::Token { .. } => "token".to_owned(),
            VoiceSignal::Resync { announces, .. } => format!("resync {}", announces.len()),
            VoiceSignal::Ready { .. } => "ready".to_owned(),
            other => format!("{other:?}"),
        });
    }
    let token = order.iter().position(|s| s == "token").expect("the token");
    assert!(
        order[token + 1..].iter().any(|s| s == "resync 1"),
        "a resync with the key follows the token: {order:?}"
    );
    h.finish().await;
}

/// A call frame carries its own id: an error answering it is never read as
/// a refusal of the join still outstanding.
#[tokio::test(start_paused = true)]
async fn an_error_answering_a_call_frame_never_fails_the_join() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.server.script(|s| s.hold_voice_tokens = true);
    h.handle
        .command(SessionCommand::VoiceJoin {
            request: owncord_core::new_request_id(),
            channel: ch(20),
            user_initiated: true,
            password: None,
        })
        .unwrap();
    h.handle
        .command(SessionCommand::VoiceFrame(VoiceFrame::Speak(VoiceSpeak {
            speaking: Some(true),
        })))
        .unwrap();
    h.until("written", Duration::from_secs(5), |h| {
        h.server.client_frames_of(TOKEN, "voice_speak").len() == 1
    })
    .await;
    let id = h.server.client_frames_of(TOKEN, "voice_speak")[0]["id"].clone();
    assert!(id.is_string(), "the frame carries an id");
    while h.voice.try_recv().is_ok() {}
    h.server.inject(
        &json!({"type": "error", "id": id, "payload": {"code": "RATE_LIMITED", "message": "slow down"}})
            .to_string(),
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    while let Ok(sig) = h.voice.try_recv() {
        assert!(
            !matches!(sig, VoiceSignal::JoinFailed { .. }),
            "the join was not refused"
        );
    }
    h.finish().await;
}

fn presence(status: UserStatus, custom: Option<&str>) -> SessionCommand {
    SessionCommand::SetPresence(PresenceChange {
        status: Some(status),
        custom_status: custom.map(str::to_owned),
        ..PresenceChange::default()
    })
}

/// UI-14: changes inside the server's 10 s budget wait and go out as the
/// last one; a refused frame goes again in the next window, and a change
/// made offline goes out once connected.
#[tokio::test(start_paused = true)]
async fn presence_changes_wait_for_the_budget_and_survive_a_refusal() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let sent = |h: &Harness| h.server.client_frames("presence_update");
    h.handle
        .command(presence(UserStatus::Dnd, Some("focus")))
        .unwrap();
    h.until("first", Duration::from_secs(5), |h| sent(h).len() == 1)
        .await;
    assert_eq!(sent(&h)[0]["payload"]["status"], "dnd");
    assert_eq!(sent(&h)[0]["payload"]["custom_status"], "focus");
    h.handle.command(presence(UserStatus::Idle, None)).unwrap();
    h.handle
        .command(presence(UserStatus::Online, None))
        .unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(sent(&h).len(), 1, "waits for the window");
    h.until("second", Duration::from_secs(10), |h| sent(h).len() == 2)
        .await;
    let second = &sent(&h)[1]["payload"];
    assert_eq!(second["status"], "online");
    assert!(second.get("custom_status").is_none());

    // Another client of the same user spent the budget: the server
    // refuses ours, and it goes again a window later.
    tokio::time::sleep(Duration::from_secs(12)).await;
    h.server.spend_presence_budget(ME);
    h.handle.command(presence(UserStatus::Idle, None)).unwrap();
    h.until("refused", Duration::from_secs(5), |h| sent(h).len() == 3)
        .await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(sent(&h).len(), 3, "waits a window after the refusal");
    h.until("retried", Duration::from_secs(10), |h| sent(h).len() == 4)
        .await;
    assert_eq!(sent(&h)[3]["payload"]["status"], "idle");

    // Changed offline: sent after the next auth.
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.handle
        .command(presence(UserStatus::Invisible, Some("")))
        .unwrap();
    h.until("reconnect", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    h.until("after auth", Duration::from_secs(15), |h| {
        sent(h).len() == 5
    })
    .await;
    let last = &sent(&h)[4]["payload"];
    assert_eq!(last["status"], "invisible");
    assert_eq!(last["custom_status"], "");
    h.finish().await;
}

/// UI-166: the game goes out once the server shows games, again after its
/// switch and after a reconnect, and a refusal is asked again only when the
/// app next says what runs.
#[tokio::test(start_paused = true)]
async fn the_running_game_follows_the_servers_switch_and_the_connection() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let sent = |h: &Harness| -> Vec<serde_json::Value> {
        let frames = h.server.client_frames("activity_update");
        frames.iter().map(|f| f["payload"].clone()).collect()
    };
    let policy = |h: &Harness, on: bool| {
        h.server
            .broadcast("game_activity_policy", json!({ "enabled": on }));
    };
    let playing = || {
        SessionCommand::Playing(Some(owncord_core::game::PlayedGame {
            name: "Hades".into(),
            game: "Hades".into(),
            started_at_ms: 7,
        }))
    };
    let pause = || tokio::time::sleep(Duration::from_millis(100));
    h.handle.command(playing()).unwrap();
    pause().await;
    assert!(sent(&h).is_empty(), "this server shows no games");
    policy(&h, true);
    pause().await;
    let hades = json!({"activity": {"name": "Hades", "started_at": 7}});
    assert_eq!(sent(&h), std::slice::from_ref(&hades));

    // Refused: quiet until the app speaks again.
    let id = h.server.client_frames("activity_update")[0]["id"].clone();
    let refusal = json!({"code": "RATE_LIMITED", "message": "slow down"});
    let frame = json!({"type": "error", "id": id, "payload": refusal});
    h.server.inject(&frame.to_string());
    pause().await;
    assert_eq!(sent(&h).len(), 1);
    h.handle.command(playing()).unwrap();
    pause().await;
    assert_eq!(sent(&h).len(), 2);
    h.handle.command(playing()).unwrap();
    policy(&h, false);
    policy(&h, true);
    pause().await;
    assert_eq!(sent(&h).len(), 3, "the switch cleared it on the server");

    h.handle.command(SessionCommand::Playing(None)).unwrap();
    pause().await;
    assert_eq!(sent(&h)[3], json!({ "activity": null }));
    h.finish().await;
}

/// A reconnect sends no status the server already has, and a status chosen
/// on another device meanwhile stays.
#[tokio::test(start_paused = true)]
async fn a_reconnect_keeps_the_status_another_device_chose() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let sent = |h: &Harness| h.server.client_frames("presence_update").len();
    h.handle
        .command(presence(UserStatus::Online, None))
        .unwrap();
    h.until("sent", Duration::from_secs(5), |h| sent(h) == 1)
        .await;
    tokio::time::sleep(Duration::from_secs(20)).await;
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.server.choose_status(ME, "invisible");
    h.until("reconnect", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    // A custom status goes out with the account's status, not with the one
    // last chosen here.
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(sent(&h), 1, "nothing was put back");
    h.handle
        .command(SessionCommand::SetPresence(PresenceChange {
            custom_status: Some("brb".to_owned()),
            ..PresenceChange::default()
        }))
        .unwrap();
    h.until("text", Duration::from_secs(5), |h| sent(h) == 2)
        .await;
    let last = &h.server.client_frames("presence_update")[1]["payload"];
    assert_eq!(last["status"], "invisible");
    h.finish().await;
}

/// UI-84: a status for an hour shows when it ends and goes back to Online by
/// itself. One another device chose meanwhile stays.
#[tokio::test(start_paused = true)]
async fn a_status_for_an_hour_ends_unless_another_device_chose_one() {
    use owncord_core::WallClock as _;

    const HOUR: i64 = 3_600_000;
    let fake = server();
    fake.script(|s| {
        s.ready_patches.push_back(json!({"members": [{
            "id": ME, "username": "me", "role": "member", "status": "online",
        }]}));
    });
    let mut h = Harness::mem(fake);
    h.connected().await;
    let me = owncord_proto::UserId::new(ME).unwrap();
    let sent = |h: &Harness| -> Vec<String> {
        (h.server.client_frames("presence_update").iter())
            .map(|f| f["payload"]["status"].as_str().unwrap().to_owned())
            .collect()
    };
    let for_an_hour = |h: &Harness| {
        let until = i64::try_from(h.clock.now_ms()).unwrap() + HOUR;
        h.handle
            .command(SessionCommand::SetPresence(PresenceChange {
                status: Some(UserStatus::Dnd),
                until_ms: Some(until),
                ..PresenceChange::default()
            }))
            .unwrap();
        until
    };
    let until = for_an_hour(&h);
    h.until("sent", Duration::from_secs(5), |h| sent(h) == ["dnd"])
        .await;
    h.until("the end shows", Duration::from_secs(5), |h| {
        h.pump();
        (h.view.presence.get(&me)).is_some_and(|p| p.until_ms == Some(until))
    })
    .await;
    tokio::time::sleep(Duration::from_secs(3_500)).await;
    assert_eq!(sent(&h), ["dnd"], "the hour is not over");
    h.until("the end", Duration::from_secs(120), |h| {
        sent(h) == ["dnd", "online"]
    })
    .await;
    h.pump();
    assert_eq!(h.view.presence[&me].status, UserStatus::Online);
    assert_eq!(h.view.presence[&me].until_ms, None);

    tokio::time::sleep(Duration::from_secs(20)).await;
    for_an_hour(&h);
    h.until("sent again", Duration::from_secs(5), |h| sent(h).len() == 3)
        .await;
    tokio::time::sleep(Duration::from_secs(20)).await;
    h.server.inject(
        &json!({"type": "presence", "payload": {"user_id": ME, "status": "invisible"}}).to_string(),
    );
    h.until("the other device", Duration::from_secs(5), |h| {
        h.pump();
        h.view.presence[&me].status == UserStatus::Invisible
    })
    .await;
    tokio::time::sleep(Duration::from_secs(7_200)).await;
    assert_eq!(sent(&h).len(), 3, "nothing put Online over it");
    h.finish().await;
}

/// An Idle chosen here stays chosen when `ready` shows the viewer Online,
/// as it does while another device is active.
#[tokio::test(start_paused = true)]
async fn a_chosen_idle_survives_a_ready_that_hides_it() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.handle.command(presence(UserStatus::Idle, None)).unwrap();
    let sent = |h: &Harness| h.server.client_frames("presence_update").len();
    h.until("sent", Duration::from_secs(5), |h| sent(h) == 1)
        .await;
    let me = owncord_proto::UserId::new(ME).unwrap();
    for n in 2..4 {
        tokio::time::sleep(Duration::from_secs(20)).await;
        h.server.script(|s| {
            s.force_full = true;
            s.ready_patches.push_back(json!({"members": [{
                "id": ME, "username": "me", "role": "member", "status": "online",
            }]}));
        });
        h.server.cut_all();
        h.until("reconnect", Duration::from_secs(60), |h| {
            h.auths().len() == n
        })
        .await;
        h.connected().await;
        h.handle.command(SessionCommand::Away(false)).unwrap();
        tokio::time::sleep(Duration::from_secs(20)).await;
        assert_eq!(sent(&h), 1, "no Online goes out");
        h.pump();
        assert_eq!(h.view.presence[&me].status, UserStatus::Idle);
    }
    h.finish().await;
}

/// Closed while automatically idle: the next session is Online again once
/// the app says the user is there.
#[tokio::test(start_paused = true)]
async fn an_automatic_idle_of_an_earlier_run_ends() {
    let s = server();
    s.choose_status(ME, "idle");
    let mut h = Harness::mem(s);
    h.connected().await;
    h.handle.command(SessionCommand::Away(false)).unwrap();
    h.until("online", Duration::from_secs(5), |h| {
        h.server
            .client_frames("presence_update")
            .iter()
            .any(|f| f["payload"]["status"] == "online")
    })
    .await;
    h.finish().await;
}

/// The roster kinds `voice_state` and `voice_leave` that enter the session
/// task leave the accumulator as `VoiceRosterChanged` carrying the whole
/// roster; the same row again sends none.
#[tokio::test(start_paused = true)]
async fn voice_frames_reach_the_accumulator_as_roster_deltas() {
    use owncord_core::DeltaKind;
    let mut h = Harness::mem(server());
    h.connected().await;
    h.pump();
    let rosters = |h: &mut Harness| -> Vec<Vec<i64>> {
        h.acc
            .take_all()
            .iter()
            .flat_map(|g| g.deltas.iter())
            .filter_map(|d| match &d.kind {
                DeltaKind::VoiceRosterChanged { roster, .. } => {
                    Some(roster.iter().map(|r| r.user_id.get()).collect())
                }
                _ => None,
            })
            .collect()
    };
    h.server.inject(&voice_state(2, 10));
    let mut seen = Vec::new();
    h.until("a roster delta", Duration::from_secs(10), |h| {
        seen.extend(rosters(h));
        !seen.is_empty()
    })
    .await;
    assert_eq!(seen, [vec![2]]);
    h.server.inject(&voice_state(2, 10));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(rosters(&mut h).is_empty(), "the same row again");
    h.server.inject(
        &json!({"type": "voice_leave", "payload": {"channel_id": 10, "user_id": 2}}).to_string(),
    );
    let mut seen = Vec::new();
    h.until("the leave", Duration::from_secs(10), |h| {
        seen.extend(rosters(h));
        !seen.is_empty()
    })
    .await;
    assert_eq!(seen, [Vec::<i64>::new()]);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn server_wide_frames_reach_the_view_and_an_older_pin_list_is_ignored() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.until(
        "default policies from auth_ok",
        Duration::from_secs(10),
        |h| {
            h.pump();
            h.view.policies.is_some()
        },
    )
    .await;
    let pins = |ids: &[i64], rev: u64| {
        json!({"type": "sidebar_pins_update", "payload": {"channel_ids": ids, "rev": rev}})
            .to_string()
    };
    h.server.inject(&pins(&[2, 1], 5));
    h.server.inject(&pins(&[2], 4));
    h.server.inject(
        &json!({"type": "nsfw_ack", "payload": {"channel_id": 2, "acknowledged": true}})
            .to_string(),
    );
    h.server.inject(
        &json!({"type": "upload_policy", "payload": {"blocked_extensions": ["exe"], "allowed_extensions": []}})
            .to_string(),
    );
    h.server.broadcast(
        "emoji_update",
        json!({"emoji": [{"id": 3, "shortcode": "wave", "url": "/api/v1/emoji/3/image"}]}),
    );
    h.until("frames applied", Duration::from_secs(10), |h| {
        h.pump();
        h.view.emoji.len() == 1
    })
    .await;
    assert_eq!(h.view.sidebar_pins, [ch(2), ch(1)]);
    assert!(
        h.view
            .channels
            .iter()
            .any(|c| c.id == ch(2) && c.nsfw_acknowledged)
    );
    let policies = h.view.policies.clone().unwrap();
    assert_eq!(policies.upload.blocked_extensions, ["exe"]);
    assert_eq!(
        h.handle.counters().decode_failures.load(Ordering::SeqCst),
        0
    );
    h.finish().await;
}

/// F5b: neither set is in `ready`, so each `ready` reads the emoji and
/// sticker lists; a reconnect reads them again and an emoji added while
/// the session was away shows.
#[tokio::test]
async fn each_ready_reads_the_emoji_and_sticker_lists() {
    let emoji = |id: i64, code: &str| json!({"id": id, "shortcode": code, "url": format!("/api/v1/emoji/{id}/image")});
    let s = server();
    s.set_assets(
        vec![emoji(3, "wave")],
        vec![json!({"id": 1, "name": "Hello", "emoji": null, "url": "/api/v1/stickers/1/image"})],
    );
    let mut h = Harness::mem(s);
    h.connected().await;
    h.until("lists read", Duration::from_secs(10), |h| {
        h.pump();
        h.view.emoji.len() == 1 && h.view.stickers.len() == 1
    })
    .await;
    assert_eq!(&*h.view.stickers[0].name, "Hello");

    h.server
        .set_assets(vec![emoji(3, "wave"), emoji(4, "blob")], Vec::new());
    h.server.cut_all();
    h.until(
        "read again after the reconnect",
        Duration::from_secs(20),
        |h| {
            h.pump();
            h.view.emoji.len() == 2 && h.view.stickers.is_empty()
        },
    )
    .await;
    assert!(h.server.emoji_reads() >= 2);
    assert_eq!(&*h.view.emoji[0].shortcode, "blob");
    h.finish().await;
}

/// A list that could not be read is asked for again after a reconnect that
/// replays events and brings no `ready`.
#[tokio::test(start_paused = true)]
async fn an_emoji_list_that_failed_is_read_after_a_resume() {
    let s = server();
    s.set_assets(vec![json!("not an emoji")], Vec::new());
    let mut h = Harness::mem(s);
    h.connected().await;
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    assert_eq!((h.server.emoji_reads(), h.view.emoji.len()), (1, 0));

    let wave = json!({"id": 3, "shortcode": "wave", "url": "/api/v1/emoji/3/image"});
    h.server.set_assets(vec![wave], Vec::new());
    for emoji_reads in [2, 2] {
        let auths = h.auths().len();
        h.server.cut_all();
        h.until("resumed", Duration::from_secs(60), |h| {
            h.auths().len() > auths
        })
        .await;
        h.connected().await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        h.pump();
        assert_eq!(h.view.emoji.len(), 1);
        assert_eq!(h.server.emoji_reads(), emoji_reads, "read once");
    }
    h.finish().await;
}

/// The measurement server (B3): its whole `ready` is accepted.
#[tokio::test(start_paused = true)]
async fn a_populated_server_reaches_the_client() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "owl");
    server.populate(100, 500);
    let mut h = Harness::mem(server);
    h.connected().await;
    h.until("members and channels", Duration::from_secs(5), |h| {
        h.pump();
        h.view.members.len() == 500 && h.view.channels.len() == 103
    })
    .await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_message_queued_before_the_first_ready_takes_the_servers_clock() {
    const SERVER_NOW: u64 = 1_800_000_000_000 - 3_600_000;
    let mut h = Harness::mem(server());
    h.conn().fail_next_dials(1);
    h.server.script(|s| {
        s.ready_patches
            .push_back(json!({"server_time_ms": SERVER_NOW}))
    });
    let ticket = h.handle.send_message(ch(1), "early".to_owned()).unwrap();
    let first = ticket.result.await.unwrap().unwrap();
    h.until("written", Duration::from_secs(60), |h| {
        h.server.client_frames("chat_send").len() == 1
    })
    .await;
    let sends = h.server.client_frames("chat_send");
    let wire = sends[0]["payload"]["client_message_id"].as_str().unwrap();
    let written = ClientMessageId::parse(wire).unwrap();
    assert_ne!(written, first);
    assert!(written.millis().abs_diff(SERVER_NOW) < 60_000, "{wire}");
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_full_outbox_gives_up_failed_messages_of_a_channel_that_is_gone() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.server.script(|s| s.refuse_sends = Some("FORBIDDEN"));
    for i in 0..64 {
        let t = h.handle.send_message(ch(2), format!("{i}")).unwrap();
        t.result.await.unwrap().unwrap();
    }
    h.until("refused", Duration::from_secs(60), |h| {
        h.server.client_frames("chat_send").len() == 64
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let full = h.handle.send_message(ch(1), "full".to_owned()).unwrap();
    assert!(full.result.await.unwrap().is_err());
    h.server.broadcast("channel_delete", json!({"id": 2}));
    tokio::time::sleep(Duration::from_secs(1)).await;
    let room = h.handle.send_message(ch(1), "room".to_owned()).unwrap();
    assert!(room.result.await.unwrap().is_ok());
    h.finish().await;
}
