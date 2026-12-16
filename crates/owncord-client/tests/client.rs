//! Client tests: call ownership across devices (edge case 2), teardown with
//! an in-flight `voice_token`, restart rejoin, sign-in with TOTP and canary
//! secrets. The session reaches the fake server in memory under paused
//! tokio time (G-120).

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

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_client::{
    Client, ClientError, ClientHandle, ClientTimings, ConnectParams, SignInApi, SignInStep,
    TeardownKind, sign_in,
};
use owncord_core::{ConnectionState, DeltaKind, SessionConfig, VisiblePanes};
use owncord_proto::payloads::{LoginOutcome, LoginRequest, VerifyTotpRequest};
use owncord_proto::{ChannelId, SessionId};
use owncord_testserver::{FakeServer, MOVED, ManualClock, MemConnector};
use owncord_transport::TransportError;
use owncord_voice_api::{
    CallOwnership, DisconnectReason, FakeVoiceEngine, VoiceDirective, output_channel,
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use tokio::time::Instant;

const A: &str = "device-a";
const B: &str = "device-b";

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

fn server() -> FakeServer {
    let s = FakeServer::new();
    s.add_account(A, 7, "me");
    s.add_account(B, 7, "me");
    s
}

fn start(timings: ClientTimings) -> (Client, Arc<FakeVoiceEngine>) {
    let (tx, rx) = output_channel();
    let engine = Arc::new(FakeVoiceEngine::new(tx));
    let client = Client::start(engine.clone(), rx, timings, || {}).unwrap();
    (client, engine)
}

fn params(server: &FakeServer, token: &str) -> ConnectParams {
    ConnectParams {
        profile: format!("fake/{token}"),
        token: SecretString::from(token),
        connector: Arc::new(MemConnector::new(server.clone())),
        history: server.history(),
        config: SessionConfig::default(),
        clock: Arc::new(ManualClock::new(1_800_000_000_000)),
        identity_public_key: None,
        first_sign_in: false,
        leave_owed: false,
    }
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn connected(h: &ClientHandle, sid: SessionId) {
    let st = h.connection_state(sid).unwrap();
    until("connected", || {
        matches!(*st.borrow(), ConnectionState::Connected { .. })
    })
    .await;
}

fn connects(engine: &FakeVoiceEngine) -> usize {
    engine
        .directives()
        .iter()
        .filter(|d| matches!(d, VoiceDirective::Connect { .. }))
        .count()
}

/// Edge case 2: this client and another device of the same user are both
/// connected. Joining voice on one moves the call; the other shows "in a
/// call on another device" and never rejoins on its own.
#[tokio::test(start_paused = true)]
async fn edge_case_2_call_moves_between_devices_without_rejoin() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    let mut other = server.virtual_device(B);

    // The other device joins: this client sees the call elsewhere.
    other.send(
        "voice_join",
        json!({"channel_id": 10, "user_initiated": true}),
    );
    until("elsewhere", || {
        h.ownership(sid) == CallOwnership::ElsewhereOnAccount { channel: ch(10) }
    })
    .await;
    assert_eq!(connects(&engine), 0);

    // "Move call here": a user click.
    h.join_voice(sid, ch(10)).unwrap();
    until("held here", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    assert_eq!(connects(&engine), 1);
    let joins = server.client_frames_of(A, "voice_join");
    assert_eq!(joins.len(), 1);
    assert_eq!(joins[0]["payload"]["user_initiated"], true);
    let moved = other
        .received()
        .into_iter()
        .any(|f| f["type"] == "voice_disconnected" && f["payload"]["reason"] == MOVED);
    assert!(moved, "the other device was told the call moved");
    assert_eq!(other.call(), None);

    // The other device takes the call back.
    other.send(
        "voice_join",
        json!({"channel_id": 10, "user_initiated": true}),
    );
    until("moved away", || {
        h.ownership(sid) == CallOwnership::ElsewhereOnAccount { channel: ch(10) }
    })
    .await;
    let disconnected = engine.directives().into_iter().any(|d| {
        matches!(
            d,
            VoiceDirective::Disconnect {
                reason: DisconnectReason::MovedToOtherDevice,
                ..
            }
        )
    });
    assert!(disconnected, "the engine left the room");
    assert_eq!(other.call(), Some(10));

    // Both stay connected, and nothing rejoins: not over time, not after a
    // reconnect of this client.
    tokio::time::sleep(Duration::from_secs(90)).await;
    server.cut_token(A);
    tokio::time::sleep(Duration::from_secs(1)).await;
    connected(&h, sid).await;
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(server.authed(), 2);
    assert_eq!(
        server.client_frames_of(A, "voice_join").len(),
        1,
        "no rejoin"
    );
    assert!(
        server.client_frames_of(A, "voice_leave").is_empty(),
        "never left a call held elsewhere"
    );
    assert_eq!(connects(&engine), 1);
    assert_eq!(
        h.ownership(sid),
        CallOwnership::ElsewhereOnAccount { channel: ch(10) }
    );
    assert_eq!(other.call(), Some(10));
    h.shutdown().await;
}

/// Teardown while a `voice_token` is in flight: the token never reaches
/// the engine, every task is joined, the barrier is last, and the next
/// session of the profile waits for the barrier's acknowledgement.
#[tokio::test(start_paused = true)]
async fn teardown_with_an_in_flight_voice_token() {
    let server = server();
    let timings = ClientTimings {
        barrier: Duration::from_secs(1),
        ..ClientTimings::default()
    };
    let (client, engine) = start(timings);
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    server.script(|s| s.hold_voice_tokens = true);
    h.join_voice(sid, ch(10)).unwrap();
    until("join written", || {
        server.client_frames_of(A, "voice_join").len() == 1
    })
    .await;

    // The token leaves the server, then teardown starts before it is read.
    server.release_voice_tokens();
    let started = Instant::now();
    let report = h.teardown(sid, TeardownKind::SignOut).await;
    assert!(
        started.elapsed() <= Duration::from_secs(4),
        "bounded by the deadlines"
    );
    assert!(!report.leave_owed, "no call was held, so no leave is owed");
    assert_eq!(
        connects(&engine),
        0,
        "the late token never reached the engine"
    );
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert!(matches!(
        h.connection_state(sid),
        Err(ClientError::NoSession)
    ));
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(connects(&engine), 0);

    // The barrier is the last group of the session.
    let groups = h.deltas().take_all();
    let last = groups.iter().rev().find(|g| g.session_id == sid).unwrap();
    assert!(matches!(last.deltas[0].kind, DeltaKind::SessionEnded));

    // A new session of the same profile waits for the acknowledgement.
    assert!(matches!(
        h.connect(params(&server, A)).await,
        Err(ClientError::BarrierPending)
    ));
    h.ack_session_ended(sid);
    let next = h.connect(params(&server, A)).await.unwrap();
    connected(&h, next).await;
    h.shutdown().await;
}

/// Teardown with the call held here sends `voice_leave` over the open
/// socket before the close, and the engine leaves the room.
#[tokio::test(start_paused = true)]
async fn teardown_with_a_held_call_leaves_first() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.join_voice(sid, ch(10)).unwrap();
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    let report = h.teardown(sid, TeardownKind::SwitchServer).await;
    assert!(!report.leave_owed);
    assert!(!report.aborted);
    assert_eq!(server.client_frames_of(A, "voice_leave").len(), 1);
    let left = engine.directives().into_iter().any(|d| {
        matches!(
            d,
            VoiceDirective::Disconnect {
                reason: DisconnectReason::SessionEnded,
                ..
            }
        )
    });
    assert!(left);
    h.shutdown().await;
}

/// After a `server_restart` drop, a call held here rejoins with one
/// ordinary `voice_join` (no `user_initiated`).
#[tokio::test(start_paused = true)]
async fn a_held_call_rejoins_once_after_a_server_restart() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.join_voice(sid, ch(10)).unwrap();
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    server.restart_notice(2, 1_000);
    tokio::time::sleep(Duration::from_millis(100)).await;
    server.restart_process(0);
    until("rejoined", || {
        server.client_frames_of(A, "voice_join").len() == 2
    })
    .await;
    until("held again", || connects(&engine) == 2).await;
    let joins = server.client_frames_of(A, "voice_join");
    assert!(joins[1]["payload"].get("user_initiated").is_none());
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(
        server.client_frames_of(A, "voice_join").len(),
        2,
        "exactly one rejoin"
    );
    h.shutdown().await;
}

// ---------------------------------------------------------------------------
// Sign-in and canary secrets
// ---------------------------------------------------------------------------

const CANARY_PASSWORD: &str = "canary-pw-5b1f0e";
const CANARY_PARTIAL: &str = "canary-partial-9d2c41";
const CANARY_CODE: &str = "731905";
const CANARY_TOKEN: &str = "canary-token-e47a03";

struct FakeApi;

impl SignInApi for FakeApi {
    fn login(
        &self,
        request: LoginRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<LoginOutcome, TransportError>> + Send + '_>>
    {
        Box::pin(async move {
            if request.password.expose_secret() == CANARY_PASSWORD {
                Ok(LoginOutcome::NeedsTotp {
                    partial_token: SecretString::from(CANARY_PARTIAL),
                })
            } else {
                Err(TransportError::Connect)
            }
        })
    }

    fn verify_totp(
        &self,
        partial_token: SecretString,
        request: VerifyTotpRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<LoginOutcome, TransportError>> + Send + '_>>
    {
        Box::pin(async move {
            if partial_token.expose_secret() == CANARY_PARTIAL
                && request.code.expose_secret() == CANARY_CODE
            {
                Ok(LoginOutcome::SignedIn {
                    token: SecretString::from(CANARY_TOKEN),
                    user: None,
                    recovery_codes_remaining: None,
                })
            } else {
                Err(TransportError::Connect)
            }
        })
    }
}

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Canary secrets: password, partial token, TOTP code, session token and
/// voice token pass through sign-in (with a wrong code first), connect,
/// send and a voice join; none appears in any log line or `Debug` output.
#[tokio::test(start_paused = true)]
async fn canary_secrets_never_reach_logs_or_debug() {
    let captured = Captured::default();
    let sink = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing_subscriber::filter::LevelFilter::TRACE)
        .with_writer(move || sink.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let mut debug = String::new();

    let api: Arc<dyn SignInApi> = Arc::new(FakeApi);
    let step = sign_in(
        Arc::clone(&api),
        "me".to_owned(),
        SecretString::from(CANARY_PASSWORD),
    )
    .await
    .unwrap();
    debug.push_str(&format!("{step:?}"));
    let SignInStep::NeedsTotp(challenge) = step else {
        panic!("TOTP expected")
    };
    let (challenge, err) = challenge
        .verify(SecretString::from("000000"))
        .await
        .unwrap_err();
    debug.push_str(&format!("{challenge:?} {err:?}"));
    let step = challenge
        .verify(SecretString::from(CANARY_CODE))
        .await
        .unwrap();
    debug.push_str(&format!("{step:?}"));
    let SignInStep::SignedIn(signed) = step else {
        panic!("signed in expected")
    };
    assert_eq!(signed.token.expose_secret(), CANARY_TOKEN);

    let server = FakeServer::new();
    server.add_account(CANARY_TOKEN, 7, "me");
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let mut p = params(&server, CANARY_TOKEN);
    p.token = signed.token;
    p.profile = "fake/canary".to_owned();
    debug.push_str(&format!("{p:?}"));
    let sid = h.connect(p).await.unwrap();
    connected(&h, sid).await;
    h.navigate(VisiblePanes {
        session_id: Some(sid),
        main_channel: Some(ch(1)),
        ..VisiblePanes::default()
    });
    let ticket = h.send_message(sid, ch(1), "hello".to_owned()).unwrap();
    let _ = ticket.result.await;
    h.join_voice(sid, ch(10)).unwrap();
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    debug.push_str(&format!("{:?}", engine.directives()));
    debug.push_str(&format!("{:?}", h.deltas().take_all()));
    debug.push_str(&format!("{:?} {h:?} {client:?}", h.session(sid).unwrap()));
    h.shutdown().await;

    let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    for secret in [
        CANARY_PASSWORD,
        CANARY_PARTIAL,
        CANARY_CODE,
        CANARY_TOKEN,
        "lk-token",
    ] {
        assert!(!logs.contains(secret), "a secret reached the logs");
        assert!(!debug.contains(secret), "a secret reached Debug output");
    }
    assert!(!debug.is_empty());
}
