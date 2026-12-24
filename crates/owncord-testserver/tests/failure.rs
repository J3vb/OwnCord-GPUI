//! A session task that stops on an error of its own shows it.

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
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use owncord_core::{
    ConnectionState, DeltaGroup, DeltaSink, PushOutcome, ServerSession, SessionConfig,
    SessionParams, SharedAccumulator, TerminalReason, VisiblePanes,
};
use owncord_proto::SessionId;
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use secrecy::SecretString;
use serde_json::json;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

/// Takes everything until it is told to fail.
struct Failing {
    inner: SharedAccumulator,
    now: AtomicBool,
}

impl DeltaSink for Failing {
    fn push(&self, group: DeltaGroup) -> PushOutcome {
        assert!(!self.now.load(Ordering::Acquire), "told to fail");
        self.inner.push(group)
    }
}

#[tokio::test(start_paused = true)]
async fn a_session_task_that_fails_does_not_stay_connected() {
    let server = FakeServer::new();
    server.add_account("device-a", 7, "me");
    let sink = Arc::new(Failing {
        inner: SharedAccumulator::new(|| {}),
        now: AtomicBool::new(false),
    });
    let (voice, _signals) = mpsc::channel(256);
    let (_panes, panes) = watch::channel(VisiblePanes::default());
    let session = ServerSession::spawn(SessionParams {
        session_id: SessionId::new(1).unwrap(),
        token: SecretString::from("device-a"),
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
        sink: sink.clone(),
        alerts: None,
        voice,
        panes,
        first_sign_in: false,
        leave_owed: false,
        rng_seed: Some(42),
        parent: CancellationToken::new(),
    });
    let mut state = session.handle().state();
    let wait = Duration::from_secs(60);
    let connected = state.wait_for(|s| matches!(s, ConnectionState::Connected { .. }));
    tokio::time::timeout(wait, connected)
        .await
        .unwrap()
        .unwrap();

    sink.now.store(true, Ordering::Release);
    let user = json!({"id": 2, "username": "two", "role_ids": []});
    server.broadcast("member_join", json!({"user": user, "status": "online"}));
    let ended = state.wait_for(|s| matches!(s, ConnectionState::Terminal(TerminalReason::Failed)));
    tokio::time::timeout(wait, ended).await.unwrap().unwrap();
}
