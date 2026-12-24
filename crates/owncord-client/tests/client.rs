//! Client tests: call ownership across devices (edge case 2), teardown with
//! an in-flight `voice_token`, restart rejoin, ending calls the server
//! ended, the profile barrier, shutdown within one budget, sign-out, sign-in
//! with TOTP and canary secrets. The session reaches the fake server in memory under paused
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

use std::future::Future;
use std::io::Write;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_client::settings::{SettingValue, registry};
use owncord_client::{
    AccountData, CallMedia, CallStatus, Client, ClientError, ClientHandle, ClientTimings,
    ConnectParams, IdentityError, JOIN_ANSWER_WAIT, KeyChange, LOST_SETTLE, PeerPinStore,
    REFRESH_EVERY, REFRESH_GAP, RegisterStep, Registration, SignInApi, SignInError, SignInStep,
    SignOutApi, TeardownKind, VoiceNotice, connect_then_remember, load_identity, recover, register,
    sign_in,
};
use owncord_core::{ConnectionState, DeltaKind, SessionConfig, VisiblePanes, VoiceSignal};
use owncord_platform::{
    AccountKind, Keychain, KeychainAccount, KeyringBackend, PlatformError, SecretBackend,
};
use owncord_proto::payloads::{
    CallEnd, LoginOutcome, LoginRequest, RecoverRequest, RegisterOutcome, RegisterRequest,
    RestUser, VerifyTotpRequest, VoiceQuality, VoiceStateRow,
};
use owncord_proto::{ChannelId, SessionId, UserId, WsErrorCode};
use owncord_testserver::{FakeServer, MOVED, ManualClock, MemConnector};
use owncord_transport::TransportError;
use owncord_voice_api::{
    CallOwnership, CallSecurity, DeviceId, DeviceInfo, DeviceKind, DeviceReport, DeviceSelection,
    DeviceStatus, DisconnectReason, EngineBusy, EngineState, FakeVoiceEngine, IdentitySecret,
    JoinAttempt, MemoryPinBook, MicLevel, OutboundSignal, PeerSecurity, PeerTrust, SharedSound,
    SoundSource, TEST_IDENTITY_PUBLIC, TalkGate, VoiceDirective, VoiceEngine, VoiceError,
    VoiceInboundEvent, VoiceOutput, VoiceOutputKind, VoiceOwner, output_channel, test_security,
};
use secrecy::{ExposeSecret, SecretSlice, SecretString};
use serde_json::json;
use tokio::time::Instant;

const A: &str = "device-a";
const B: &str = "device-b";

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

fn uid(id: i64) -> UserId {
    UserId::new(id).unwrap()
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
    params_with(server, token, MemConnector::new(server.clone()))
}

fn params_with(server: &FakeServer, token: &str, conn: MemConnector) -> ConnectParams {
    ConnectParams {
        profile: format!("fake/{token}"),
        token: SecretString::from(token),
        connector: Arc::new(conn),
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

    // "Move call here": a user click. No identity yet: nothing is joined.
    assert!(matches!(
        h.join_voice(sid, ch(10)),
        Err(ClientError::VoiceNotReady)
    ));
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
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
    assert_eq!(
        *h.call_status().borrow(),
        CallStatus::Idle,
        "the voice panel closes"
    );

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
/// the engine, the join the server already served is ended with one
/// `voice_leave`, every task is joined, the barrier is last, and the next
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
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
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
    assert!(!report.leave_owed, "the leave went out on the open socket");
    assert_eq!(
        connects(&engine),
        0,
        "the late token never reached the engine"
    );
    assert_eq!(server.client_frames_of(A, "voice_leave").len(), 1);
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
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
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
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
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
    assert!(
        server.client_frames_of(A, "voice_leave").is_empty(),
        "a rejoin is one voice_join, no voice_leave"
    );
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(_)));
    h.shutdown().await;
}

async fn held(server: &FakeServer, h: &ClientHandle) -> SessionId {
    let sid = h.connect(params(server, A)).await.unwrap();
    connected(h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    sid
}

fn removed_by_server(engine: &FakeVoiceEngine) -> bool {
    engine.directives().into_iter().any(|d| {
        matches!(
            d,
            VoiceDirective::Disconnect {
                reason: DisconnectReason::RemovedByServer,
                ..
            }
        )
    })
}

/// The user leaves before the `voice_token` arrives: the join is given up
/// with a `voice_leave`, so the server does not keep a call nobody holds,
/// and the late token never reaches the engine.
#[tokio::test(start_paused = true)]
async fn leaving_before_the_token_arrives_ends_the_join_on_the_server() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    server.script(|s| s.hold_voice_tokens = true);
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("joined on the server", || {
        server.call_of_token(A) == Some(10)
    })
    .await;
    h.leave_voice(sid);
    until("left on the server", || server.call_of_token(A).is_none()).await;
    server.release_voice_tokens();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert_eq!(
        connects(&engine),
        0,
        "the late token never reached the engine"
    );
    assert_eq!(server.call_of_token(A), None);
    assert_eq!(
        h.voice()
            .counters()
            .stray_tokens
            .load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    h.shutdown().await;
}

/// A `voice_leave` broadcast for this user in the held channel means the
/// server ended the call: the engine leaves, ownership clears, and no
/// `voice_leave` is sent back.
#[tokio::test(start_paused = true)]
async fn a_held_call_ends_on_a_voice_leave_for_this_user() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    server.broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
    until("ended", || h.ownership(sid) == CallOwnership::None).await;
    assert!(removed_by_server(&engine));
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    h.shutdown().await;
}

/// The socket was away longer than the server keeps a call: the roster of
/// the full resync no longer lists this user, and the client joins again,
/// once, with a join the user did not ask for. One the server refuses (a
/// kick meanwhile) ends the call, and the user is told.
#[tokio::test(start_paused = true)]
async fn a_call_lost_while_the_socket_was_away_is_joined_again() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    server.script(|s| s.force_full = true);
    // The fake keeps no membership across a reconnect.
    server.cut_token(A);
    until("joined again", || {
        connects(&engine) == 2 && matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    let joins = server.client_frames_of(A, "voice_join");
    assert_eq!(joins.len(), 2);
    assert!(joins[1]["payload"].get("user_initiated").is_none());
    assert_eq!(server.call_of_token(A), Some(10));

    server.script(|s| {
        s.force_full = true;
        s.refuse_joins = vec![(10, "FORBIDDEN")];
    });
    server.cut_token(A);
    until("ended", || {
        server.client_frames_of(A, "voice_join").len() == 3
            && h.ownership(sid) == CallOwnership::None
            && *h.call_status().borrow() == CallStatus::Idle
    })
    .await;
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    let why = CallEnd::Refused(WsErrorCode::Forbidden);
    assert_eq!(notices(&h), [disconnected(sid, 10, why)]);
    h.shutdown().await;
}

/// The same for a socket that resumed by replay: it brings the user's own
/// `voice_leave`. Once the socket is settled, such a leave ends the call.
#[tokio::test(start_paused = true)]
async fn a_replayed_leave_of_the_held_call_joins_again() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    server.cut_token(A);
    server.broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
    until("joined again", || {
        connects(&engine) == 2 && matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    server.broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
    until("ended", || h.ownership(sid) == CallOwnership::None).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(server.client_frames_of(A, "voice_join").len(), 2);
    assert!(notices(&h).is_empty());
    h.shutdown().await;
}

/// A kick that was replayed is followed by its reason: the rejoin already
/// on its way is given up, and the user is told once.
#[tokio::test(start_paused = true)]
async fn a_kick_met_after_a_drop_ends_the_rejoin() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    server.script(|s| s.swallow_joins = true);
    server.cut_token(A);
    server.broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
    until("rejoin sent", || {
        server.client_frames_of(A, "voice_join").len() == 2
    })
    .await;
    server.inject_to(
        A,
        &json!({"type": "voice_disconnected", "payload": {"channel_id": 10, "reason": "Out"}})
            .to_string(),
    );
    until("idle", || *h.call_status().borrow() == CallStatus::Idle).await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(connects(&engine), 1);
    assert_eq!(notices(&h), [disconnected(sid, 10, CallEnd::Unsaid)]);
    h.shutdown().await;
}

/// While the socket was away the user moved the call to another device: the
/// replay brings the `voice_leave` first. It is not taken back, whether the
/// other device's `voice_state` or the notice of the move follows. Without
/// the leave that `voice_state` ends the call too, but not one sent again.
#[tokio::test(start_paused = true)]
async fn a_call_moved_to_another_device_during_a_drop_is_not_taken_back() {
    for (left, told) in [(true, false), (true, true), (false, false)] {
        let server = server();
        let (client, engine) = start(ClientTimings::default());
        let h = client.handle();
        let sid = held(&server, &h).await;
        let me = json!({"channel_id": 11, "user_id": 7, "username": "me"});
        server.cut_token(A);
        if left {
            server.broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
        } else {
            server.broadcast("voice_state", me.clone());
            tokio::time::sleep(LOST_SETTLE * 10).await;
            assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(_)));
        }
        if told {
            until("resumed", || server.auth_count() == 2).await;
            server.inject_to(
                A,
                &json!({"type": "voice_disconnected",
                    "payload": {"channel_id": 10, "reason": MOVED}})
                .to_string(),
            );
        } else {
            server.broadcast("voice_state", me);
        }
        let channel = ch(if told { 10 } else { 11 });
        let elsewhere = CallOwnership::ElsewhereOnAccount { channel };
        until("elsewhere", || h.ownership(sid) == elsewhere).await;
        tokio::time::sleep(LOST_SETTLE * 10).await;
        assert_eq!(server.client_frames_of(A, "voice_join").len(), 1);
        assert!(server.client_frames_of(A, "voice_leave").is_empty());
        assert_eq!(connects(&engine), 1);
        assert_eq!(notices(&h), [disconnected(sid, 10, CallEnd::OtherDevice)]);
        h.shutdown().await;
    }
}

/// Two clicks before the first is answered: the server grants the first
/// channel and refuses the second. The user is in neither, here and on the
/// server, whether a call was held before or not.
#[tokio::test(start_paused = true)]
async fn a_granted_join_whose_successor_is_refused_is_left() {
    for (holds, second) in [(false, 12), (true, 12), (true, 10)] {
        let server = server();
        let (client, engine) = start(ClientTimings::default());
        let h = client.handle();
        let sid = if holds {
            held(&server, &h).await
        } else {
            let sid = h.connect(params(&server, A)).await.unwrap();
            connected(&h, sid).await;
            h.set_voice_security(sid, test_security(uid(7))).unwrap();
            sid
        };
        // Back to the held channel too, which now has a password.
        server.script(|s| s.voice_passwords = vec![(second, "tulip")]);
        h.join_voice(sid, ch(11)).unwrap();
        h.join_voice(sid, ch(second)).unwrap();
        until("left on the server", || {
            server.client_frames_of(A, "voice_leave").len() == 1
        })
        .await;
        until("nothing left", || {
            server.call_of_token(A).is_none() && h.ownership(sid) == CallOwnership::None
        })
        .await;
        assert_eq!(*h.call_status().borrow(), CallStatus::Idle);
        assert_eq!(connects(&engine), usize::from(holds));
        assert_eq!(
            notices(&h),
            [refused(sid, second, Some(WsErrorCode::PasswordRequired))]
        );
        h.shutdown().await;
    }
}

/// Away and back before the first answer: the first token is the first
/// join's, and the call is the last one's.
#[tokio::test(start_paused = true)]
async fn clicking_away_and_back_before_an_answer_joins_the_last_click() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    server.script(|s| s.hold_voice_joins = true);
    h.join_voice(sid, ch(10)).unwrap();
    h.join_voice(sid, ch(11)).unwrap();
    let last = h.join_voice(sid, ch(10)).unwrap();
    until("asked", || {
        server.client_frames_of(A, "voice_join").len() == 3
    })
    .await;
    server.release_voice_joins();
    until(
        "held",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.request_id == last),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    assert_eq!(connects(&engine), 1);
    assert_eq!(notices(&h), []);
    h.shutdown().await;
}

/// Away to a full channel and back before any answer: the server is still
/// in the first join's channel and answers the last one `ALREADY_JOINED`.
/// The first token is the call.
#[tokio::test(start_paused = true)]
async fn back_from_a_refused_channel_before_an_answer_keeps_the_call() {
    let server = server();
    server.script(|s| s.refuse_joins = vec![(11, "CHANNEL_FULL")]);
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    server.script(|s| s.hold_voice_joins = true);
    h.join_voice(sid, ch(10)).unwrap();
    h.join_voice(sid, ch(11)).unwrap();
    let last = h.join_voice(sid, ch(10)).unwrap();
    until("asked", || {
        server.client_frames_of(A, "voice_join").len() == 3
    })
    .await;
    server.release_voice_joins();
    until(
        "held",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.request_id == last),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    assert_eq!(server.call_of_token(A), Some(10));
    assert_eq!(connects(&engine), 1);
    assert_eq!(notices(&h), []);
    h.shutdown().await;
}

/// A double click on a channel: one join, and no refusal for the second.
#[tokio::test(start_paused = true)]
async fn a_second_click_before_the_answer_sends_no_second_join() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    server.script(|s| s.hold_voice_joins = true);
    let first = h.join_voice(sid, ch(10)).unwrap();
    assert_eq!(h.join_voice(sid, ch(10)).unwrap(), first);
    until("asked", || {
        !server.client_frames_of(A, "voice_join").is_empty()
    })
    .await;
    server.release_voice_joins();
    until(
        "held",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.request_id == first),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(server.client_frames_of(A, "voice_join").len(), 1);
    assert_eq!(connects(&engine), 1);
    assert_eq!(notices(&h), []);
    h.shutdown().await;
}

/// A server closed while its connection is down: the leave it owes goes
/// with the next sign-in to it.
#[tokio::test(start_paused = true)]
async fn a_leave_owed_at_teardown_goes_with_the_next_sign_in() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until(
        "held",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(10)),
    )
    .await;
    server.cut_token(A);
    let report = h.teardown(sid, TeardownKind::SwitchServer).await;
    assert!(report.leave_owed, "{report:?}");
    h.ack_session_ended(sid);
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    until("left", || {
        server.client_frames_of(A, "voice_leave").len() == 1
    })
    .await;
    h.shutdown().await;
}

/// A join given up as unanswered is granted after all: the server left the
/// held call for it, so nothing is held any more.
#[tokio::test(start_paused = true)]
async fn a_grant_that_comes_too_late_ends_the_held_call_too() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    server.script(|s| s.hold_voice_tokens = true);
    h.join_voice(sid, ch(11)).unwrap();
    until("both ended", || {
        server.call_of_token(A) == Some(11) && h.ownership(sid) == CallOwnership::None
    })
    .await;
    tokio::time::sleep(JOIN_ANSWER_WAIT * 2).await;
    server.release_voice_tokens();
    until("left", || server.call_of_token(A).is_none()).await;
    assert_eq!(h.ownership(sid), CallOwnership::None);
    h.shutdown().await;
}

/// Out of a call, a join of another channel is one `voice_join`: the call
/// goes on until the server grants the new channel, and a refusal (here a
/// full channel, then a password) leaves it as it was.
#[tokio::test(start_paused = true)]
async fn a_refused_switch_keeps_the_call() {
    let server = server();
    server.script(|s| {
        s.refuse_joins = vec![(11, "CHANNEL_FULL")];
        s.voice_passwords = vec![(12, "open sesame")];
    });
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(before) = h.ownership(sid) else {
        panic!("held")
    };
    h.join_voice(sid, ch(11)).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    h.join_voice(sid, ch(11)).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    h.join_voice(sid, ch(12)).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(h.ownership(sid), CallOwnership::HeldHere(before));
    assert!(
        matches!(&*h.call_status().borrow(), CallStatus::Held { owner, .. } if *owner == before)
    );
    assert_eq!(server.call_of_token(A), Some(10));
    assert_eq!(connects(&engine), 1);

    h.join_voice_with_password(sid, ch(12), SecretString::from("open sesame"))
        .unwrap();
    until(
        "held in 12",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(12)),
    )
    .await;
    assert_eq!(connects(&engine), 2);
    assert!(engine.directives().iter().any(|d| matches!(d,
        VoiceDirective::Disconnect { owner, reason: DisconnectReason::UserLeft }
            if *owner == before)));
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    assert_eq!(
        notices(&h),
        [
            refused(sid, 11, Some(WsErrorCode::ChannelFull)),
            refused(sid, 12, Some(WsErrorCode::PasswordRequired)),
        ]
    );
    h.shutdown().await;
}

/// A join the server never answers is given up after a while: with a
/// `voice_leave` when no call is held, without one when that call goes on.
#[tokio::test(start_paused = true)]
async fn an_unanswered_join_is_given_up() {
    let server = server();
    server.script(|s| s.swallow_joins = true);
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    let start = Instant::now();
    h.join_voice(sid, ch(10)).unwrap();
    until("given up", || *h.call_status().borrow() == CallStatus::Idle).await;
    assert!(start.elapsed() >= JOIN_ANSWER_WAIT);
    until("left", || {
        server.client_frames_of(A, "voice_leave").len() == 1
    })
    .await;

    server.script(|s| s.swallow_joins = false);
    h.join_voice(sid, ch(10)).unwrap();
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    server.script(|s| s.swallow_joins = true);
    h.join_voice(sid, ch(11)).unwrap();
    tokio::time::sleep(JOIN_ANSWER_WAIT * 2).await;
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(10)));
    assert_eq!(server.client_frames_of(A, "voice_leave").len(), 1);
    assert_eq!(connects(&engine), 1);
    assert_eq!(
        notices(&h),
        [refused(sid, 10, None), refused(sid, 11, None)]
    );
    h.shutdown().await;
}

/// A call on one server ends, with a `voice_leave`, only once the other
/// server grants the user's new join.
#[tokio::test(start_paused = true)]
async fn a_switch_to_another_server_leaves_the_old_call_once_granted() {
    let (one, two) = (server(), server());
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let first = held(&one, &h).await;
    let second = h.connect(params(&two, B)).await.unwrap();
    connected(&h, second).await;
    h.set_voice_security(second, test_security(uid(7))).unwrap();
    two.script(|s| s.refuse_joins = vec![(10, "CHANNEL_FULL")]);
    h.join_voice(second, ch(10)).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(matches!(h.ownership(first), CallOwnership::HeldHere(_)));
    assert_eq!(one.call_of_token(A), Some(10));

    two.script(|s| s.refuse_joins.clear());
    h.join_voice(second, ch(10)).unwrap();
    until("held on the second", || {
        matches!(h.ownership(second), CallOwnership::HeldHere(_))
    })
    .await;
    assert_eq!(h.ownership(first), CallOwnership::None);
    until("left the first", || one.call_of_token(A).is_none()).await;
    assert_eq!(two.call_of_token(B), Some(10));
    assert_eq!(connects(&engine), 2);
    h.shutdown().await;
}

/// The leave of an earlier stay in a channel, arriving once the user is
/// back in it, is not about the call they hold.
#[tokio::test(start_paused = true)]
async fn a_late_leave_of_an_earlier_stay_keeps_the_new_call() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let left = || VoiceSignal::Left {
        channel: ch(10),
        user: uid(7),
    };
    // Out and in again: the token is here before the old stay's leave.
    server.script(|s| s.silent_leaves = true);
    h.leave_voice(sid);
    h.join_voice(sid, ch(10)).unwrap();
    until("held again", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    h.voice().on_signal(sid, left());
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(_)));
    h.voice().on_signal(sid, left());
    assert_eq!(h.ownership(sid), CallOwnership::None);
    h.shutdown().await;
}

/// The user's own row in the channel they just switched from can come behind
/// the switch, until the `voice_leave` there; the same row after that is a
/// call on another device. So it is for a call a new socket still had.
#[tokio::test(start_paused = true)]
async fn a_late_row_of_the_channel_left_keeps_the_new_call() {
    for new_socket in [false, true] {
        let server = server();
        let (client, _engine) = start(ClientTimings::default());
        let h = client.handle();
        let sid = held(&server, &h).await;
        if new_socket {
            let ready = VoiceSignal::Ready {
                me: uid(7),
                roster: vec![own_row(false, false)],
                after_restart: false,
                complete: true,
                away: Duration::ZERO,
            };
            h.voice().on_signal(sid, ready);
        }
        server.script(|s| s.swallow_joins = true);
        let granted = VoiceSignal::Token {
            channel: ch(11),
            request: Some(h.join_voice(sid, ch(11)).unwrap()),
            url: "/livekit".into(),
            direct_url: None,
            token: SecretString::from("lk-token"),
            key_holder: true,
        };
        h.voice().on_signal(sid, granted);
        let in_11 =
            || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(11));
        assert!(in_11());
        let late = || VoiceSignal::State(own_row(true, false));
        h.voice().on_signal(sid, late());
        assert!(in_11(), "new socket: {new_socket}");
        let (channel, user) = (ch(10), uid(7));
        h.voice()
            .on_signal(sid, VoiceSignal::Left { channel, user });
        assert!(in_11());
        h.voice().on_signal(sid, late());
        let elsewhere = CallOwnership::ElsewhereOnAccount { channel };
        assert_eq!(h.ownership(sid), elsewhere);
        assert_eq!(notices(&h), [disconnected(sid, 11, CallEnd::OtherDevice)]);
        h.shutdown().await;
    }
}

/// An engine that gives up the call ends it here and on the server, so the
/// user is no silent member (or key holder) of the channel; the user is
/// told why. During a switch no `voice_leave` goes out that could end what
/// the new join is granted, only one if it is refused.
#[tokio::test(start_paused = true)]
async fn a_call_the_engine_gives_up_is_left_on_the_server() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let give_up = |owner, error| {
        let engine = engine.clone();
        async move {
            let ended = EngineState::Disconnected(DisconnectReason::ConnectionLost);
            for kind in [VoiceOutputKind::Error(error), VoiceOutputKind::State(ended)] {
                engine.emit(VoiceOutput { owner, kind }).await.unwrap();
            }
        }
    };
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let no_key = VoiceError::E2ee(owncord_voice_api::E2eeFailure::NoRoomKey);
    give_up(owner, no_key.clone()).await;
    until("left on the server", || server.call_of_token(A).is_none()).await;
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert_eq!(server.client_frames_of(A, "voice_leave").len(), 1);

    h.join_voice(sid, ch(10)).unwrap();
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    server.script(|s| s.swallow_joins = true);
    let request = h.join_voice(sid, ch(11)).unwrap();
    give_up(owner, VoiceError::Connect).await;
    until("ended", || h.ownership(sid) == CallOwnership::None).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(server.client_frames_of(A, "voice_leave").len(), 1);
    h.voice().on_signal(
        sid,
        VoiceSignal::JoinFailed {
            request,
            code: Some(WsErrorCode::ChannelFull),
            sent: true,
        },
    );
    until("left on the server", || server.call_of_token(A).is_none()).await;
    let failed = |error| VoiceNotice::Failed {
        session: sid,
        channel: ch(10),
        error,
        was_connected: false,
    };
    assert_eq!(
        notices(&h),
        [
            failed(no_key),
            failed(VoiceError::Connect),
            refused(sid, 11, Some(WsErrorCode::ChannelFull)),
        ]
    );
    h.shutdown().await;
}

/// The access token is refreshed every four minutes while a call is held,
/// and soon after the socket was away; one the server does not answer is
/// asked for again a minute later.
#[tokio::test(start_paused = true)]
async fn the_access_token_of_a_held_call_is_refreshed() {
    let server = server();
    server.script(|s| s.voice_bitrate = Some(128_000));
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let tokens = || {
        let list = engine.directives();
        list.iter()
            .filter(|d| {
                matches!(d, VoiceDirective::RefreshToken { token, .. }
                    if token.0.expose_secret() == "lk-token-2")
            })
            .count()
    };
    let asked = || server.client_frames_of(A, "voice_token_refresh").len();
    until("the server's bit rate", || {
        engine.directives().iter().any(|d| {
            matches!(
                d,
                VoiceDirective::SetMicBitrate {
                    bitrate: 128_000,
                    ..
                }
            )
        })
    })
    .await;
    let CallStatus::Held { media, .. } = h.voice().call_status() else {
        panic!("no call");
    };
    assert_eq!(media.sound, Some((128_000, VoiceQuality::High)));
    tokio::time::sleep(REFRESH_EVERY - Duration::from_secs(1)).await;
    assert_eq!(asked(), 0);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!((asked(), tokens()), (1, 1));
    tokio::time::sleep(REFRESH_EVERY).await;
    assert_eq!((asked(), tokens()), (2, 2));

    // A resumed socket keeps the membership on a real server; the fake
    // does not, so it leaves this refresh unanswered.
    server.cut_token(A);
    tokio::time::sleep(REFRESH_GAP + Duration::from_secs(5)).await;
    connected(&h, sid).await;
    assert_eq!(asked(), 3, "not before the server takes one");
    tokio::time::sleep(REFRESH_GAP).await;
    assert_eq!((asked(), tokens()), (4, 2), "asked again");
    assert_eq!(connects(&engine), 1);
    h.leave_voice(sid);
    tokio::time::sleep(REFRESH_EVERY * 2).await;
    assert_eq!(asked(), 4, "no call, no refresh");
    h.shutdown().await;
}

#[path = "client/moves.rs"]
mod moves;

/// A join-to-create hub is answered with `voice_moved` (reason
/// `temp_room`) and no token: the client joins the room with one ordinary
/// `voice_join` and holds the call there.
#[tokio::test(start_paused = true)]
async fn a_join_to_create_hub_joins_the_temp_room() {
    let server = server();
    server.script(|s| s.join_to_create = vec![(20, 31)]);
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(20)).unwrap();
    until(
        "held in the room",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(31)),
    )
    .await;
    let joins = server.client_frames_of(A, "voice_join");
    assert_eq!(joins.len(), 2);
    assert_eq!(joins[0]["payload"]["channel_id"], 20);
    assert_eq!(joins[0]["payload"]["user_initiated"], true);
    assert_eq!(joins[1]["payload"]["channel_id"], 31);
    assert!(joins[1]["payload"].get("user_initiated").is_none());
    assert_eq!(connects(&engine), 1);
    assert_eq!(server.call_of_token(A), Some(31));
    assert!(notices(&h).is_empty(), "the user asked for this move");
    h.shutdown().await;
}

/// The same out of a held call: it goes on until the room is granted, and
/// a hub that sends the user to the room they are in changes nothing.
#[tokio::test(start_paused = true)]
async fn a_join_to_create_hub_keeps_the_call_until_the_room_is_granted() {
    let server = server();
    server.script(|s| {
        s.join_to_create = vec![(20, 31)];
        s.refuse_joins = vec![(31, "CHANNEL_FULL")];
    });
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    h.join_voice(sid, ch(20)).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(10)));
    server.script(|s| s.refuse_joins.clear());
    h.join_voice(sid, ch(20)).unwrap();
    until(
        "held in the room",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(31)),
    )
    .await;
    h.join_voice(sid, ch(20)).unwrap();
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(31)));
    assert_eq!(connects(&engine), 2);
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    assert_eq!(
        notices(&h),
        [refused(sid, 31, Some(WsErrorCode::ChannelFull))]
    );
    h.shutdown().await;
}

/// A `voice_leave` that found the session's command queue full is not
/// lost: it is queued at the next chance (here teardown) and written.
#[tokio::test(start_paused = true)]
async fn a_leave_that_found_the_queue_full_is_sent_later() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    server.script(|s| s.hold_voice_tokens = true);
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("joined on the server", || {
        server.call_of_token(A) == Some(10)
    })
    .await;
    // Nothing awaits here, so the session task cannot drain the queue.
    let session = h.session(sid).unwrap();
    while session.command(filler()).is_ok() {}
    h.leave_voice(sid);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    let report = h.teardown(sid, TeardownKind::SwitchServer).await;
    assert!(!report.leave_owed, "{report:?}");
    assert_eq!(server.client_frames_of(A, "voice_leave").len(), 1);
    assert_eq!(server.call_of_token(A), None);
    assert_eq!(connects(&engine), 0);
    h.shutdown().await;
}

/// A command the session drops at once: trimming a window it has not got.
fn filler() -> owncord_core::SessionCommand {
    owncord_core::SessionCommand::ReleaseHistory {
        window: owncord_core::WindowKey(ch(999)),
    }
}

fn fill_commands(h: &ClientHandle, sid: SessionId) {
    // Nothing awaits after this, so the session task cannot drain the queue.
    let session = h.session(sid).unwrap();
    while session.command(filler()).is_ok() {}
}

/// A join that finds the session's command queue full answers `Busy` and
/// leaves the held call as it was.
#[tokio::test(start_paused = true)]
async fn a_busy_join_keeps_the_held_call() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let before = engine.directives().len();
    fill_commands(&h, sid);
    assert!(matches!(h.join_voice(sid, ch(11)), Err(ClientError::Busy)));
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(_)));
    assert_eq!(
        engine.directives().len(),
        before,
        "nothing reached the engine"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(server.client_frames_of(A, "voice_leave").is_empty());
    assert_eq!(server.call_of_token(A), Some(10));
    h.shutdown().await;
}

/// A join that finds the session's command queue full answers `Busy` and
/// keeps the outstanding join: its token is still accepted.
#[tokio::test(start_paused = true)]
async fn a_busy_join_keeps_the_outstanding_join() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    server.script(|s| s.hold_voice_tokens = true);
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("joined on the server", || {
        server.call_of_token(A) == Some(10)
    })
    .await;
    fill_commands(&h, sid);
    assert!(matches!(h.join_voice(sid, ch(11)), Err(ClientError::Busy)));
    tokio::time::sleep(Duration::from_millis(50)).await;
    server.release_voice_tokens();
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    assert_eq!(connects(&engine), 1);
    assert_eq!(
        h.voice()
            .counters()
            .stray_tokens
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    h.shutdown().await;
}

/// A server-side leave on one session expects a `voice_moved` to rejoin;
/// a join on another session in the meantime supersedes it, so a late
/// `voice_moved` on the first session takes nothing from the second.
#[tokio::test(start_paused = true)]
async fn a_join_elsewhere_supersedes_an_expected_move() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let a = held(&server, &h).await;
    let b = h.connect(params(&server, B)).await.unwrap();
    connected(&h, b).await;
    server.broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
    until("ended on a", || h.ownership(a) == CallOwnership::None).await;
    h.set_voice_security(b, test_security(uid(7))).unwrap();
    h.join_voice(b, ch(11)).unwrap();
    until(
        "held on b",
        || matches!(h.ownership(b), CallOwnership::HeldHere(o) if o.channel == ch(11)),
    )
    .await;
    server.inject_to(
        A,
        &json!({"type": "voice_moved", "payload": {"to_channel_id": 12}}).to_string(),
    );
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(
        server.client_frames_of(A, "voice_join").len(),
        1,
        "no rejoin on a"
    );
    assert!(matches!(h.ownership(b), CallOwnership::HeldHere(o) if o.channel == ch(11)));
    assert_eq!(server.call_of_token(B), Some(11));
    h.shutdown().await;
}

/// The user leaves while the rejoin after a `server_restart` waits for its
/// token: the rejoin is given up with a `voice_leave`, and the late token
/// never reaches the engine.
#[tokio::test(start_paused = true)]
async fn a_leave_during_the_restart_rejoin_ends_the_call() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    server.script(|s| s.hold_voice_tokens = true);
    server.restart_notice(2, 1_000);
    tokio::time::sleep(Duration::from_millis(100)).await;
    server.restart_process(0);
    until("rejoin written", || {
        server.client_frames_of(A, "voice_join").len() == 2
    })
    .await;
    h.leave_voice(sid);
    until("left on the server", || server.call_of_token(A).is_none()).await;
    server.release_voice_tokens();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert_eq!(
        connects(&engine),
        1,
        "the late token never reached the engine"
    );
    assert_eq!(server.call_of_token(A), None);
    assert_eq!(server.client_frames_of(A, "voice_join").len(), 2);
    h.shutdown().await;
}

/// A resync that stands in for dropped call signals ends a held call the
/// roster no longer lists; a plain resync leaves it to the roster.
#[tokio::test(start_paused = true)]
async fn a_lossy_resync_reconciles_the_held_call() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let voice = h.voice();
    voice.on_signal(
        sid,
        VoiceSignal::Resync {
            roster: Vec::new(),
            announces: Vec::new(),
            watching: Arc::default(),
            lost: false,
        },
    );
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(_)));
    voice.on_signal(
        sid,
        VoiceSignal::Resync {
            roster: Vec::new(),
            announces: Vec::new(),
            watching: Arc::default(),
            lost: true,
        },
    );
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert!(removed_by_server(&engine));
    h.shutdown().await;
}

/// A lossy resync with a join outstanding gives the join up with a
/// `voice_leave`; its token, if one comes, never reaches the engine.
#[tokio::test(start_paused = true)]
async fn a_lossy_resync_gives_up_an_outstanding_join() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    server.script(|s| s.hold_voice_tokens = true);
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("joined on the server", || {
        server.call_of_token(A) == Some(10)
    })
    .await;
    h.voice().on_signal(
        sid,
        VoiceSignal::Resync {
            roster: Vec::new(),
            announces: Vec::new(),
            watching: Arc::default(),
            lost: true,
        },
    );
    until("left on the server", || server.call_of_token(A).is_none()).await;
    server.release_voice_tokens();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert_eq!(connects(&engine), 0);
    assert_eq!(notices(&h), [refused(sid, 10, None)]);
    h.shutdown().await;
}

/// The barrier is set when teardown starts: a connect of the same profile
/// while the teardown runs waits for it instead of starting a second
/// session; a live profile cannot connect twice.
#[tokio::test(start_paused = true)]
async fn a_profile_has_one_session_at_a_time() {
    let server = server();
    let timings = ClientTimings {
        barrier: Duration::from_secs(1),
        ..ClientTimings::default()
    };
    let (client, _engine) = start(timings);
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    assert!(matches!(
        h.connect(params(&server, A)).await,
        Err(ClientError::ProfileLive)
    ));
    let mut teardown = Box::pin(h.teardown(sid, TeardownKind::SwitchServer));
    // One poll runs step 1 and stops at the first await.
    assert!(
        tokio::time::timeout(Duration::ZERO, &mut teardown)
            .await
            .is_err()
    );
    assert!(matches!(
        h.connect(params(&server, A)).await,
        Err(ClientError::BarrierPending)
    ));
    teardown.await;
    h.ack_session_ended(sid);
    let next = h.connect(params(&server, A)).await.unwrap();
    connected(&h, next).await;
    h.shutdown().await;
}

/// Shutdown keeps to one budget: a session whose socket never closes is
/// cut at the shared deadline, and the voice engine is still closed.
#[tokio::test(start_paused = true)]
async fn shutdown_closes_the_engine_within_one_budget() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let conn = MemConnector::new(server.clone());
    let sid = h
        .connect(params_with(&server, A, conn.clone()))
        .await
        .unwrap();
    connected(&h, sid).await;
    conn.stall_writes(true);
    let started = Instant::now();
    let report = h.shutdown_within(Duration::from_secs(1)).await;
    assert!(
        started.elapsed() <= Duration::from_secs(1),
        "took {:?}",
        started.elapsed()
    );
    assert!(report.aborted);
    assert_eq!(engine.close_count(), 1);
    assert_eq!(conn.open_halves(), 0, "the session's tasks were joined");
}

/// Holding a borrow of the ownership watch while another thread publishes
/// never blocks orchestrator calls: the map is published after the state
/// lock is released.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ownership_is_published_outside_the_state_lock() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    let voice = h.voice();
    let watch = h.call_ownership();
    let borrowed = watch.borrow();
    let row: VoiceStateRow =
        serde_json::from_value(json!({"channel_id": 10, "user_id": 7, "username": "me"})).unwrap();
    // This thread changes ownership and waits for the watch's write lock.
    let v = Arc::clone(&voice);
    let publisher = std::thread::spawn(move || v.on_signal(sid, VoiceSignal::State(row)));
    std::thread::sleep(Duration::from_millis(200));
    // Meanwhile another orchestrator call must not wait for that publish.
    let v = Arc::clone(&voice);
    let (tx, rx) = std::sync::mpsc::channel();
    let caller = std::thread::spawn(move || {
        v.set_security(sid, test_security(uid(7))).unwrap();
        let _ = tx.send(v.join(sid, ch(11), None).is_ok());
    });
    let joined = rx.recv_timeout(Duration::from_secs(5));
    drop(borrowed);
    publisher.join().unwrap();
    caller.join().unwrap();
    assert_eq!(
        joined,
        Ok(true),
        "join completed while the watch was borrowed"
    );
    h.shutdown().await;
}

struct FakeLogout(Mutex<Vec<String>>);

impl SignOutApi for FakeLogout {
    fn logout(
        &self,
        token: SecretString,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + '_>> {
        self.0
            .lock()
            .unwrap()
            .push(token.expose_secret().to_owned());
        Box::pin(async { Ok(()) })
    }
}

const HOST: &str = "chat.example";

fn entry(kind: AccountKind) -> KeychainAccount {
    KeychainAccount::new(kind, UserId::new(7).unwrap(), HOST).unwrap()
}

const KINDS: [AccountKind; 4] = [
    AccountKind::Token,
    AccountKind::Password,
    AccountKind::OutboxKey,
    AccountKind::Identity,
];

async fn stored(keychain: &Keychain) -> Vec<AccountKind> {
    let mut out = Vec::new();
    for k in KINDS {
        if keychain.get(&entry(k)).await.unwrap().is_some() {
            out.push(k);
        }
    }
    out
}

/// Sign-out asks the server to end the sign-in with the session's token,
/// then removes the account's token, password and outbox key from the
/// keychain and its directories, picture cache included; the identity key
/// stays. Forget does the same and removes the identity key too. A server
/// switch removes nothing.
#[tokio::test]
async fn sign_out_and_forget_remove_the_account_data() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
    // `tempfile` is owncord-persist's alone (check-deps): a scratch folder
    // under the OS temp directory, removed at the end.
    let tmp = std::env::temp_dir().join(format!("oc-sign-out-{}", std::process::id()));
    let logout = Arc::new(FakeLogout(Mutex::new(Vec::new())));

    let mut ids = Vec::new();
    for (n, kind) in [
        TeardownKind::SwitchServer,
        TeardownKind::SignOut,
        TeardownKind::Forget,
    ]
    .into_iter()
    .enumerate()
    {
        for k in KINDS {
            keychain
                .set(&entry(k), SecretString::from(format!("secret-{n}")))
                .await
                .unwrap();
        }
        let dir = tmp.join(format!("account-{n}"));
        std::fs::create_dir_all(dir.join("blobs")).unwrap();
        std::fs::write(dir.join("outbox.sealed"), b"sealed").unwrap();
        let mut p = params(&server, A);
        p.account = Some(AccountData {
            api: logout.clone(),
            keychain: keychain.clone(),
            user: UserId::new(7).unwrap(),
            host: HOST.to_owned(),
            dirs: vec![dir.clone()],
            blobs: Some(dir.join("blobs")),
            warm: None,
        });
        let sid = h.connect(p).await.unwrap();
        connected(&h, sid).await;
        let blobs = h
            .media_fetch()
            .blobs(sid)
            .expect("the picture cache opened");
        blobs.put("f-1", b"picture").unwrap();
        assert!(dir.join("blobs").join("f-1").exists());
        // The folder of an account that is not signed in goes too.
        let paths = owncord_client::AppPaths::from_root(&tmp);
        let [_, idle] = paths.account_dirs("aa", 9).unwrap();
        std::fs::create_dir_all(idle.join("blobs")).unwrap();
        std::fs::write(idle.join("blobs").join("f-9"), b"picture").unwrap();
        std::fs::create_dir_all(idle.join("opened")).unwrap();
        std::fs::write(idle.join("opened").join("a1-clip.mp4"), b"video").unwrap();
        assert!(h.clear_image_cache(Some(&paths)));
        assert!(!idle.join("opened").exists());
        assert!(!idle.join("blobs").join("f-9").exists());
        assert_eq!(blobs.get("f-1"), None, "a live session's pictures go");
        blobs.put("f-1", b"picture").unwrap();
        let report = h.teardown(sid, kind).await;
        // A write that comes after any teardown creates nothing.
        blobs.put("f-2", b"late").unwrap();
        assert!(
            !report.logout_failed && !report.cleanup_failed,
            "{report:?}"
        );
        h.ack_session_ended(sid);
        ids.push((
            kind,
            dir,
            stored(&keychain).await,
            logout.0.lock().unwrap().len(),
        ));
    }
    let [switch, sign_out, forget] = ids.try_into().unwrap();
    assert!(switch.1.exists());
    assert!(
        switch.1.join("blobs").join("f-1").exists(),
        "a switch keeps the cache's files"
    );
    assert!(
        !switch.1.join("blobs").join("f-2").exists(),
        "and closes it: no write after the switch"
    );
    assert_eq!(switch.2, KINDS.to_vec());
    assert_eq!(switch.3, 0, "no logout on a server switch");

    assert!(!sign_out.1.exists());
    assert_eq!(sign_out.2, vec![AccountKind::Identity]);
    assert_eq!(sign_out.3, 1);
    assert_eq!(
        logout.0.lock().unwrap()[0],
        A,
        "logged out with the session token"
    );

    assert!(!forget.1.exists());
    assert!(forget.2.is_empty());
    assert_eq!(
        forget.3, 2,
        "forget ends the sign-in on the server too (KEY-6)"
    );
    h.shutdown().await;
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A logout call that waits until released.
struct HeldLogout {
    called: tokio::sync::Notify,
    release: tokio::sync::watch::Sender<bool>,
}

impl SignOutApi for HeldLogout {
    fn logout(
        &self,
        _token: SecretString,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + '_>> {
        self.called.notify_one();
        let mut open = self.release.subscribe();
        Box::pin(async move {
            let _ = open.wait_for(|o| *o).await;
            Ok(())
        })
    }
}

/// Acknowledges every `SessionEnded` the pump would apply, as the UI does.
fn ack_ended(h: &ClientHandle) -> Vec<SessionId> {
    let mut ended = Vec::new();
    for g in h.deltas().take_all() {
        if g.deltas
            .iter()
            .any(|d| matches!(d.kind, DeltaKind::SessionEnded))
        {
            h.ack_session_ended(g.session_id);
            ended.push(g.session_id);
        }
    }
    ended
}

/// The account's keychain entries and directories are gone before the
/// logout call is made, and while that call runs the profile stays busy: a
/// sign-in of the same profile waits instead of starting a session whose
/// entries the sign-out would remove.
#[tokio::test(start_paused = true)]
async fn a_sign_in_waits_for_a_sign_out_in_progress() {
    let server = server();
    let timings = ClientTimings {
        barrier: Duration::from_secs(1),
        logout: Duration::from_secs(60),
        ..ClientTimings::default()
    };
    let (client, _engine) = start(timings);
    let h = client.handle();
    let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
    for k in KINDS {
        keychain
            .set(&entry(k), SecretString::from("secret"))
            .await
            .unwrap();
    }
    let dir = std::env::temp_dir().join(format!("oc-held-logout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let logout = Arc::new(HeldLogout {
        called: tokio::sync::Notify::new(),
        release: tokio::sync::watch::Sender::new(false),
    });
    let mut p = params(&server, A);
    p.account = Some(AccountData {
        api: logout.clone(),
        keychain: keychain.clone(),
        user: UserId::new(7).unwrap(),
        host: HOST.to_owned(),
        dirs: vec![dir.clone()],
        blobs: None,
        warm: None,
    });
    let sid = h.connect(p).await.unwrap();
    connected(&h, sid).await;
    let called = logout.called.notified();
    let teardown = tokio::spawn({
        let h = h.clone();
        async move { h.teardown(sid, TeardownKind::SignOut).await }
    });
    called.await;
    assert_eq!(
        stored(&keychain).await,
        vec![AccountKind::Identity],
        "local data is removed before the logout call"
    );
    assert!(!dir.exists());
    assert!(ack_ended(&h).is_empty(), "no SessionEnded yet");
    assert!(matches!(
        h.connect(params(&server, A)).await,
        Err(ClientError::BarrierPending)
    ));
    logout.release.send_replace(true);
    let report = teardown.await.unwrap();
    assert!(!report.logout_failed && !report.cleanup_failed);
    assert_eq!(ack_ended(&h), vec![sid]);
    let next = h.connect(params(&server, A)).await.unwrap();
    connected(&h, next).await;
    h.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// A keychain whose deletes each take a while, over an in-memory one, and
/// which counts the ones that finished.
struct SlowDeletes(KeyringBackend, Arc<AtomicUsize>);

impl SecretBackend for SlowDeletes {
    fn get(&self, account: &str) -> Result<Option<SecretString>, PlatformError> {
        self.0.get(account)
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), PlatformError> {
        self.0.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), PlatformError> {
        let (_tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
        let _ = rx.recv_timeout(Duration::from_millis(900));
        let done = self.0.delete(account);
        self.1.fetch_add(1, Ordering::SeqCst);
        done
    }
}

/// A keychain that takes its time does not hold the logout call back.
#[tokio::test]
async fn a_slow_keychain_does_not_delay_the_logout_call() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let deleted = Arc::new(AtomicUsize::new(0));
    let backend = SlowDeletes(KeyringBackend::in_memory().unwrap(), Arc::clone(&deleted));
    let keychain = Keychain::new(Arc::new(backend));
    for k in KINDS {
        keychain
            .set(&entry(k), SecretString::from("secret"))
            .await
            .unwrap();
    }
    let logout = Arc::new(HeldLogout {
        called: tokio::sync::Notify::new(),
        release: tokio::sync::watch::Sender::new(false),
    });
    let mut data = account(&keychain);
    data.api = logout.clone();
    let mut p = params(&server, A);
    p.account = Some(data);
    let sid = h.connect(p).await.unwrap();
    connected(&h, sid).await;
    let called = logout.called.notified();
    let teardown = tokio::spawn({
        let h = h.clone();
        async move { h.teardown(sid, TeardownKind::SignOut).await }
    });
    called.await;
    assert!(
        deleted.load(Ordering::SeqCst) < 3,
        "the keychain is still busy"
    );
    logout.release.send_replace(true);
    let report = teardown.await.unwrap();
    assert!(
        !report.logout_failed && !report.cleanup_failed,
        "{report:?}"
    );
    h.shutdown().await;
}

/// The sign-in flow writes the token to the keychain only after `connect`
/// returned `Ok`: while a sign-out of the same profile is still in its
/// cache step (entries removed, logout call outstanding), connect answers
/// `BarrierPending` and the keychain stays as the sign-out left it; once
/// the sign-out ended and its barrier is acknowledged, the next attempt
/// connects and saves, and the finished sign-out removes nothing more.
#[tokio::test(start_paused = true)]
async fn the_token_is_saved_only_after_connect_succeeds() {
    let server = server();
    let timings = ClientTimings {
        barrier: Duration::from_millis(200),
        logout: Duration::from_secs(60),
        ..ClientTimings::default()
    };
    let (client, _engine) = start(timings);
    let h = client.handle();
    let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
    for k in KINDS {
        keychain
            .set(&entry(k), SecretString::from("old-secret"))
            .await
            .unwrap();
    }
    let logout = Arc::new(HeldLogout {
        called: tokio::sync::Notify::new(),
        release: tokio::sync::watch::Sender::new(false),
    });
    let mut p = params(&server, A);
    p.account = Some(AccountData {
        api: logout.clone(),
        keychain: keychain.clone(),
        user: UserId::new(7).unwrap(),
        host: HOST.to_owned(),
        dirs: Vec::new(),
        blobs: None,
        warm: None,
    });
    let sid = h.connect(p).await.unwrap();
    connected(&h, sid).await;
    // Signing out: past the keychain removal, waiting on the logout call.
    let called = logout.called.notified();
    let sign_out = tokio::spawn({
        let h = h.clone();
        async move { h.teardown(sid, TeardownKind::SignOut).await }
    });
    called.await;
    assert_eq!(stored(&keychain).await, vec![AccountKind::Identity]);

    let res = connect_then_remember(
        &h,
        Some(&keychain),
        params(&server, A),
        Some(entry(AccountKind::Token)),
        SecretString::from("new-token"),
    )
    .await;
    assert_eq!(res, Err(ClientError::BarrierPending));
    assert_eq!(
        stored(&keychain).await,
        vec![AccountKind::Identity],
        "nothing saved while the sign-out runs"
    );

    logout.release.send_replace(true);
    let report = sign_out.await.unwrap();
    assert!(
        !report.cleanup_failed && !report.logout_failed,
        "{report:?}"
    );
    assert_eq!(ack_ended(&h), vec![sid]);
    let (next, saved) = connect_then_remember(
        &h,
        Some(&keychain),
        params(&server, A),
        Some(entry(AccountKind::Token)),
        SecretString::from("new-token"),
    )
    .await
    .unwrap();
    assert!(saved);
    connected(&h, next).await;
    let token = keychain.get(&entry(AccountKind::Token)).await.unwrap();
    assert_eq!(token.unwrap().expose_secret(), "new-token");
    h.shutdown().await;
}

/// A teardown whose caller stops waiting after step 1 still runs to the
/// end: the barrier delta arrives and the profile can connect again.
#[tokio::test(start_paused = true)]
async fn a_dropped_teardown_still_ends_the_session() {
    let server = server();
    let timings = ClientTimings {
        barrier: Duration::from_secs(1),
        ..ClientTimings::default()
    };
    let (client, _engine) = start(timings);
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    let mut teardown = Box::pin(h.teardown(sid, TeardownKind::SwitchServer));
    // One poll runs step 1; then the caller goes away.
    assert!(
        tokio::time::timeout(Duration::ZERO, &mut teardown)
            .await
            .is_err()
    );
    drop(teardown);
    until("SessionEnded", || ack_ended(&h) == vec![sid]).await;
    let next = h.connect(params(&server, A)).await.unwrap();
    connected(&h, next).await;
    h.shutdown().await;
}

// ---------------------------------------------------------------------------
// Sign-in and canary secrets
// ---------------------------------------------------------------------------

const CANARY_PASSWORD: &str = "canary-pw-5b1f0e";
const CANARY_PARTIAL: &str = "canary-partial-9d2c41";
const CANARY_CODE: &str = "731905";
const CANARY_TOKEN: &str = "canary-token-e47a03";
const CANARY_INVITE: &str = "canary-invite-51be07";
const CANARY_KIT: &str = "canary-kit-c60f1d";

struct FakeApi;

impl SignInApi for FakeApi {
    fn login(
        &self,
        request: LoginRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<LoginOutcome, SignInError>> + Send + '_>>
    {
        Box::pin(async move {
            if request.password.expose_secret() == CANARY_PASSWORD {
                Ok(LoginOutcome::NeedsTotp {
                    partial_token: SecretString::from(CANARY_PARTIAL),
                })
            } else {
                Err(TransportError::Connect.into())
            }
        })
    }

    fn verify_totp(
        &self,
        partial_token: SecretString,
        request: VerifyTotpRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<LoginOutcome, SignInError>> + Send + '_>>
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
                Err(TransportError::Connect.into())
            }
        })
    }

    fn register(
        &self,
        request: RegisterRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<RegisterOutcome, SignInError>> + Send + '_>>
    {
        Box::pin(async move {
            if request.invite_code.expose_secret() == CANARY_INVITE {
                Ok(RegisterOutcome::SignedIn {
                    token: SecretString::from(CANARY_TOKEN),
                    user: None,
                })
            } else {
                Ok(RegisterOutcome::PendingApproval)
            }
        })
    }

    fn current_user(
        &self,
        _token: SecretString,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<RestUser, SignInError>> + Send + '_>> {
        Box::pin(async { Err(TransportError::Connect.into()) })
    }

    fn recover(
        &self,
        request: RecoverRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<LoginOutcome, SignInError>> + Send + '_>>
    {
        Box::pin(async move {
            if request.kit_secret.expose_secret() == CANARY_KIT {
                Ok(LoginOutcome::SignedIn {
                    token: SecretString::from(CANARY_TOKEN),
                    user: None,
                    recovery_codes_remaining: None,
                })
            } else {
                // Never a real answer: a recovery skips the second factor.
                Ok(LoginOutcome::NeedsTotp {
                    partial_token: SecretString::from(CANARY_PARTIAL),
                })
            }
        })
    }
}

/// Registration and recovery: a session or a wait for approval, a recovery
/// answer that asks for a code is refused, and no secret shows in `Debug`.
#[tokio::test]
async fn registration_and_recovery_steps() {
    let api: Arc<dyn SignInApi> = Arc::new(FakeApi);
    let registration = |invite: Option<&str>| Registration {
        username: "me".to_owned(),
        password: SecretString::from(CANARY_PASSWORD),
        invite: invite.map(SecretString::from),
    };
    let mut debug = format!("{:?}", registration(Some(CANARY_INVITE)));
    let step = register(Arc::clone(&api), registration(Some(CANARY_INVITE)))
        .await
        .unwrap();
    debug.push_str(&format!("{step:?}"));
    let RegisterStep::SignedIn(signed) = step else {
        panic!("signed in expected")
    };
    assert_eq!(signed.token.expose_secret(), CANARY_TOKEN);
    assert!(matches!(
        register(Arc::clone(&api), registration(None))
            .await
            .unwrap(),
        RegisterStep::PendingApproval
    ));

    let recover_with = |secret: &'static str| {
        recover(
            Arc::clone(&api),
            "me".to_owned(),
            SecretString::from(secret),
            SecretString::from(CANARY_PASSWORD),
        )
    };
    let signed = recover_with(CANARY_KIT).await.unwrap();
    debug.push_str(&format!("{signed:?}"));
    assert_eq!(signed.token.expose_secret(), CANARY_TOKEN);
    let err = recover_with("other").await.unwrap_err();
    debug.push_str(&format!("{err:?}"));
    assert!(matches!(err.error, TransportError::Decode(_)), "{err:?}");
    assert!(!debug.contains("canary"), "{debug}");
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

/// Canary secrets: password, partial token, TOTP code, session token, voice
/// token and voice identity key pass through sign-in (with a wrong code first), connect,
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
    let security = test_security(uid(7));
    let pkcs8 = security.identity.expose_pkcs8().to_vec();
    debug.push_str(&format!("{security:?}"));
    h.set_voice_security(sid, security).unwrap();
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
    // The identity key: its private scalar follows the first `04 20` (OCTET
    // STRING, 32 bytes) of the PKCS#8 document; look for it as decimal
    // bytes (`{:?}` of a slice) and as hex.
    let at = pkcs8.windows(2).position(|w| w == [4, 32]).unwrap() + 2;
    let scalar = &pkcs8[at..at + 32];
    let decimal = format!("{:?}", &scalar[..8]);
    let decimal = decimal.trim_matches(['[', ']']);
    let hex: String = scalar[..8].iter().map(|b| format!("{b:02x}")).collect();
    for text in [&logs, &debug] {
        assert!(!text.contains(decimal), "the identity key leaked");
        assert!(
            !text.to_lowercase().contains(&hex),
            "the identity key leaked"
        );
    }
    assert!(!debug.is_empty());
}

/// Call security is refused unless its key parses, is the key the session
/// sent in `auth`, and belongs to the signed-in user; a refused set leaves
/// joins refused.
#[tokio::test(start_paused = true)]
async fn call_security_must_match_the_session() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let mut p = params(&server, A);
    p.identity_public_key = Some(TEST_IDENTITY_PUBLIC.to_owned());
    let sid = h.connect(p).await.unwrap();
    connected(&h, sid).await;

    let corrupt = CallSecurity {
        me: uid(7),
        identity: IdentitySecret::new(SecretSlice::from(vec![0_u8; 16])),
        pins: Arc::new(MemoryPinBook::default()),
    };
    assert!(matches!(
        h.set_voice_security(sid, corrupt),
        Err(ClientError::VoiceIdentity)
    ));
    let other_key = CallSecurity {
        identity: IdentitySecret::new(SecretSlice::from(
            owncord_crypto::IdentityKey::generate()
                .unwrap()
                .to_pkcs8()
                .unwrap()
                .to_vec(),
        )),
        ..test_security(uid(7))
    };
    assert!(matches!(
        h.set_voice_security(sid, other_key),
        Err(ClientError::VoiceIdentity)
    ));
    h.voice().on_signal(
        sid,
        VoiceSignal::Resumed {
            me: uid(7),
            after_restart: false,
            away: Duration::ZERO,
        },
    );
    assert!(matches!(
        h.set_voice_security(sid, test_security(uid(8))),
        Err(ClientError::VoiceIdentity)
    ));
    assert!(matches!(
        h.join_voice(sid, ch(10)),
        Err(ClientError::VoiceNotReady)
    ));
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
}

/// `auth_ok` naming another user than the call security was set for drops
/// it: the outstanding join is given up, its token is left on the server
/// and never reaches the engine, and later joins wait for new security.
#[tokio::test(start_paused = true)]
async fn security_for_another_user_is_dropped_with_its_join() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    server.script(|s| s.hold_voice_tokens = true);
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("joined on the server", || {
        server.call_of_token(A) == Some(10)
    })
    .await;
    h.voice().on_signal(
        sid,
        VoiceSignal::Resumed {
            me: uid(9),
            after_restart: false,
            away: Duration::ZERO,
        },
    );
    server.release_voice_tokens();
    until("left on the server", || server.call_of_token(A).is_none()).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(connects(&engine), 0, "the token never reached the engine");
    assert_eq!(h.ownership(sid), CallOwnership::None);
    let voice = h.voice();
    let counters = voice.counters();
    assert_eq!(
        counters
            .security_dropped
            .load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    assert!(matches!(
        h.join_voice(sid, ch(10)),
        Err(ClientError::VoiceNotReady)
    ));
    h.shutdown().await;
}

/// E2EE signalling of the held call flows both ways: a peer's announce and
/// offer reach the engine for the held owner, and the engine's frames reach
/// the server. A frame from an owner that no longer holds the call (a
/// superseded join) is never sent.
#[tokio::test(start_paused = true)]
async fn e2ee_signalling_flows_both_ways_for_the_held_call_only() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    server.inject_to(
        A,
        &json!({"type": "voice_state", "payload": {
            "channel_id": 10, "user_id": 2, "username": "b", "muted": false,
            "deafened": false, "camera": false, "screenshare": false,
            "server_muted": false, "server_deafened": false,
        }})
        .to_string(),
    );
    server.inject_to(
        A,
        &json!({"type": "voice_e2ee_announce", "payload": {
            "user_id": 2, "public_key": "a2V5", "signature": "c2ln", "bound_offers": true,
        }})
        .to_string(),
    );
    server.inject_to(
        A,
        &json!({"type": "voice_e2ee_offer", "payload": {
            "from_user_id": 2, "encrypted_key": "ZW5j", "iv": "aXY=",
        }})
        .to_string(),
    );
    until("announce and offer reach the engine", || {
        let d = engine.directives();
        let announce = d.iter().any(|d| {
            matches!(d, VoiceDirective::Signal { owner: o, event: VoiceInboundEvent::Announce(a) }
                if *o == owner && a.user == uid(2) && a.bound_offers && &*a.public_key == "a2V5")
        });
        let offer = d.iter().any(|d| {
            matches!(d, VoiceDirective::Signal { owner: o, event: VoiceInboundEvent::Offer(p) }
                if *o == owner && p.from == uid(2) && &*p.iv == "aXY=")
        });
        announce && offer
    })
    .await;

    let frame = |owner| VoiceOutput {
        owner,
        kind: VoiceOutputKind::Frame(OutboundSignal::Announce {
            public_key: "bXk=".into(),
            signature: "c2ln".into(),
            identity_public_key: TEST_IDENTITY_PUBLIC.into(),
            video_decode: vec!["vp8".into()],
            key_slots: true,
            bound_offers: true,
        }),
    };
    let stale = VoiceOwner {
        join_attempt: JoinAttempt(owner.join_attempt.0 + 1),
        ..owner
    };
    engine.emit(frame(stale)).await.unwrap();
    engine.emit(frame(owner)).await.unwrap();
    until("the announce is sent", || {
        !server.client_frames_of(A, "voice_e2ee_announce").is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let sent = server.client_frames_of(A, "voice_e2ee_announce");
    assert_eq!(sent.len(), 1, "only the held owner's frame is sent");
    assert_eq!(
        sent[0]["payload"]["identity_public_key"],
        json!(TEST_IDENTITY_PUBLIC)
    );
    assert_eq!(
        h.voice()
            .counters()
            .stale_outputs
            .load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    h.shutdown().await;
}

fn speak(owner: VoiceOwner) -> VoiceOutput {
    VoiceOutput {
        owner,
        kind: VoiceOutputKind::Frame(OutboundSignal::Speak(Some(true))),
    }
}

fn peer_state(user: i64) -> String {
    json!({"type": "voice_state", "payload": {
        "channel_id": 10, "user_id": user, "username": "b", "muted": false,
        "deafened": false, "camera": false, "screenshare": false,
        "server_muted": false, "server_deafened": false,
    }})
    .to_string()
}

fn lossy_resync_with_key(engine: &FakeVoiceEngine, owner: VoiceOwner) -> bool {
    engine.directives().iter().any(|d| {
        matches!(d, VoiceDirective::Signal {
            owner: o,
            event: VoiceInboundEvent::Resync { announces, lost: true, .. },
        } if *o == owner
            && announces.iter().any(|a| a.user == uid(2) && &*a.public_key == "a2V5"))
    })
}

/// The engine refuses a peer's announce and offer as busy, and again the
/// resync asked for at once. Engine outputs while it stays full ask for no
/// resync; the retry timer asks at a falling rate. Once the engine has
/// room, a lossy resync with the peer's latest announce reaches it for the
/// held call.
#[tokio::test(start_paused = true)]
async fn call_signals_the_engine_refused_come_back_in_a_resync() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let voice = h.voice();
    let busy = || voice.counters().engine_busy.load(Ordering::SeqCst);
    let asked = || voice.counters().resyncs_asked.load(Ordering::SeqCst);
    let _ = engine.take_directives();
    engine.set_busy(true);
    server.inject_to(A, &peer_state(2));
    server.inject_to(
        A,
        &json!({"type": "voice_e2ee_announce", "payload": {
            "user_id": 2, "public_key": "a2V5", "signature": "c2ln",
        }})
        .to_string(),
    );
    server.inject_to(
        A,
        &json!({"type": "voice_e2ee_offer", "payload": {
            "from_user_id": 2, "encrypted_key": "ZW5j", "iv": "aXY=",
        }})
        .to_string(),
    );
    until("the signals and a resync were refused", || {
        busy() >= 4 && asked() >= 1
    })
    .await;
    // The retry timer has backed off to its longest wait.
    tokio::time::sleep(Duration::from_secs(10)).await;
    let before = asked();
    for _ in 0..20 {
        engine.emit(speak(owner)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        asked() <= before + 1,
        "engine outputs ask for no resync: {} -> {}",
        before,
        asked()
    );
    let before = asked();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(
        asked() <= before + 6,
        "at most one ask per second while full: {} -> {}",
        before,
        asked()
    );
    engine.set_busy(false);
    assert!(
        !lossy_resync_with_key(&engine, owner),
        "the busy engine took nothing"
    );
    until("a resync with the peer's key", || {
        lossy_resync_with_key(&engine, owner)
    })
    .await;
    h.shutdown().await;
}

/// The engine refuses an offer, then a `ready` for the held call comes
/// before the resync asked for: the resync still tells the engine signals
/// were lost.
#[tokio::test(start_paused = true)]
async fn a_ready_before_the_asked_resync_keeps_it_lossy() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    server.inject_to(A, &peer_state(2));
    server.inject_to(
        A,
        &json!({"type": "voice_e2ee_announce", "payload": {
            "user_id": 2, "public_key": "a2V5", "signature": "c2ln",
        }})
        .to_string(),
    );
    until("the announce reached the engine", || {
        engine.directives().iter().any(|d| {
            matches!(
                d,
                VoiceDirective::Signal {
                    event: VoiceInboundEvent::Announce(_),
                    ..
                }
            )
        })
    })
    .await;
    let voice = h.voice();
    engine.set_busy(true);
    voice.on_signal(
        sid,
        VoiceSignal::Offer(
            serde_json::from_value(json!({
                "from_user_id": 2, "encrypted_key": "ZW5j", "iv": "aXY=",
            }))
            .unwrap(),
        ),
    );
    engine.set_busy(false);
    let roster: Vec<VoiceStateRow> = serde_json::from_value(json!([
        {"channel_id": 10, "user_id": 7, "username": "me"},
        {"channel_id": 10, "user_id": 2, "username": "b"},
    ]))
    .unwrap();
    voice.on_signal(
        sid,
        VoiceSignal::Ready {
            me: uid(7),
            roster,
            after_restart: false,
            complete: true,
            away: Duration::ZERO,
        },
    );
    until("the asked resync is lossy", || {
        lossy_resync_with_key(&engine, owner)
    })
    .await;
    h.shutdown().await;
}

/// The user leaves while the engine is full: the `Disconnect` it refused
/// reaches it once it has room, with nothing handed over before it.
#[tokio::test(start_paused = true)]
async fn a_refused_disconnect_reaches_the_engine_later() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let _ = engine.take_directives();
    engine.set_busy(true);
    h.leave_voice(sid);
    tokio::time::sleep(Duration::from_secs(3)).await;
    engine.set_busy(false);
    until("the disconnect", || {
        engine.directives().iter().any(|d| {
            matches!(d, VoiceDirective::Disconnect { owner: o, reason: DisconnectReason::UserLeft }
                if *o == owner)
        })
    })
    .await;
    assert!(
        matches!(
            engine.directives().first(),
            Some(VoiceDirective::Disconnect { .. })
        ),
        "the kept directive goes first"
    );
    h.shutdown().await;
}

fn position(engine: &FakeVoiceEngine, f: impl Fn(&VoiceDirective) -> bool) -> Option<usize> {
    engine.directives().iter().position(f)
}

/// The engine is full across a leave, a join and its token, with signals
/// for the new call: once it has room it gets the old call's
/// `Disconnect`, the new call's `Connect`, then a resync of the new call,
/// in that order.
#[tokio::test(start_paused = true)]
async fn kept_directives_reach_the_engine_in_order_before_the_resync() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(o1) = h.ownership(sid) else {
        panic!("held")
    };
    let _ = engine.take_directives();
    engine.set_busy(true);
    h.join_voice(sid, ch(11)).unwrap();
    until(
        "held in 11",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(11)),
    )
    .await;
    let CallOwnership::HeldHere(o2) = h.ownership(sid) else {
        panic!("held")
    };
    let mut state = peer_state(2);
    state = state.replace("\"channel_id\":10", "\"channel_id\":11");
    server.inject_to(A, &state);
    server.inject_to(
        A,
        &json!({"type": "voice_e2ee_announce", "payload": {
            "user_id": 2, "public_key": "a2V5", "signature": "c2ln",
        }})
        .to_string(),
    );
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(
        engine.directives().is_empty(),
        "the busy engine took nothing"
    );
    engine.set_busy(false);
    until("a resync of the new call", || {
        position(&engine, |d| {
            matches!(d, VoiceDirective::Signal { owner, event: VoiceInboundEvent::Resync { .. } }
                if *owner == o2)
        })
        .is_some()
    })
    .await;
    let disconnect = position(
        &engine,
        |d| matches!(d, VoiceDirective::Disconnect { owner, .. } if *owner == o1),
    );
    let connect = position(
        &engine,
        |d| matches!(d, VoiceDirective::Connect { owner, .. } if *owner == o2),
    );
    let resync = position(&engine, |d| {
        matches!(d, VoiceDirective::Signal { owner, event: VoiceInboundEvent::Resync { .. } }
            if *owner == o2)
    });
    assert_eq!(disconnect, Some(0), "{:?}", engine.directives());
    assert_eq!(connect, Some(1), "{:?}", engine.directives());
    assert!(resync > connect);
    h.shutdown().await;
}

/// Kept directives stay bounded: a second `Resumed` of the call replaces
/// the kept one, and a `Disconnect` of a call whose `Connect` is still
/// kept drops both.
#[tokio::test(start_paused = true)]
async fn kept_directives_collapse_per_call() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let voice = h.voice();
    let _ = engine.take_directives();
    engine.set_busy(true);
    for _ in 0..3 {
        voice.on_signal(
            sid,
            VoiceSignal::Resumed {
                me: uid(7),
                after_restart: false,
                away: Duration::ZERO,
            },
        );
    }
    engine.set_busy(false);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let resumed = engine
        .take_directives()
        .iter()
        .filter(|d| matches!(d, VoiceDirective::Resumed { .. }))
        .count();
    assert_eq!(resumed, 1);

    server.script(|s| s.hold_voice_tokens = true);
    h.join_voice(sid, ch(11)).unwrap();
    until("joined on the server", || {
        server.call_of_token(A) == Some(11)
    })
    .await;
    let _ = engine.take_directives();
    engine.set_busy(true);
    server.release_voice_tokens();
    until(
        "held in 11",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(11)),
    )
    .await;
    h.leave_voice(sid);
    engine.set_busy(false);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let d = engine.directives();
    assert!(
        !d.iter().any(|d| matches!(
            d,
            VoiceDirective::Connect { .. } | VoiceDirective::Disconnect { .. }
        )),
        "{d:?}"
    );
    h.shutdown().await;
}

/// An engine whose close takes a while and that has room again once it
/// began: it counts directives handed to it after that.
struct SlowClose {
    fake: Arc<FakeVoiceEngine>,
    closing: AtomicBool,
    late: AtomicUsize,
}

impl VoiceEngine for SlowClose {
    fn submit(&self, d: VoiceDirective) -> Result<(), EngineBusy> {
        if self.closing.load(Ordering::SeqCst) {
            self.late.fetch_add(1, Ordering::SeqCst);
        }
        self.fake.submit(d)
    }

    fn devices(&self) -> Vec<DeviceInfo> {
        self.fake.devices()
    }

    fn close(&self) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>> {
        self.closing.store(true, Ordering::SeqCst);
        self.fake.set_busy(false);
        Box::pin(tokio::time::sleep(Duration::from_millis(900)))
    }
}

/// Shutdown while the engine is full and a directive is kept for it:
/// nothing is handed to the engine once its close has begun.
#[tokio::test(start_paused = true)]
async fn nothing_reaches_the_engine_after_its_close_began() {
    let server = server();
    let (tx, rx) = output_channel();
    let fake = Arc::new(FakeVoiceEngine::new(tx));
    let engine = Arc::new(SlowClose {
        fake: Arc::clone(&fake),
        closing: AtomicBool::new(false),
        late: AtomicUsize::new(0),
    });
    let client = Client::start(engine.clone(), rx, ClientTimings::default(), || {}).unwrap();
    let h = client.handle();
    let sid = held(&server, &h).await;
    fake.set_busy(true);
    // The old call's Disconnect and the new call's Connect are kept.
    h.join_voice(sid, ch(11)).unwrap();
    until(
        "held in 11",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(11)),
    )
    .await;
    let _ = h.shutdown().await;
    assert_eq!(engine.late.load(Ordering::SeqCst), 0);
}

/// The call is made while the session's command queue is full: the frames
/// the engine sends for it still reach the server, as a call frame needs
/// no other command before it.
#[tokio::test(start_paused = true)]
async fn a_call_made_on_a_full_command_queue_still_sends_its_frames() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    server.script(|s| s.hold_voice_tokens = true);
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    let request = h.join_voice(sid, ch(10)).unwrap();
    until("joined on the server", || {
        server.call_of_token(A) == Some(10)
    })
    .await;
    fill_commands(&h, sid);
    h.voice().on_signal(
        sid,
        VoiceSignal::Token {
            channel: ch(10),
            request: Some(request),
            url: "/livekit".to_owned(),
            direct_url: None,
            token: SecretString::from("t"),
            key_holder: false,
        },
    );
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    assert_eq!(connects(&engine), 1);
    tokio::time::sleep(Duration::from_millis(50)).await;
    engine.emit(speak(owner)).await.unwrap();
    until("the frame is written", || {
        !server.client_frames_of(A, "voice_speak").is_empty()
    })
    .await;
    h.shutdown().await;
}

fn account(keychain: &Keychain) -> AccountData {
    AccountData {
        api: Arc::new(FakeLogout(Mutex::new(Vec::new()))),
        keychain: keychain.clone(),
        user: uid(7),
        host: HOST.to_owned(),
        dirs: Vec::new(),
        blobs: None,
        warm: None,
    }
}

/// Two first loads racing (a sign-out and back in before the first load
/// landed) end with one key: the one the keychain keeps.
#[tokio::test]
async fn racing_first_loads_agree_on_one_identity_key() {
    let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
    let (a, b) = tokio::join!(
        load_identity(&keychain, uid(7), HOST),
        load_identity(&keychain, uid(7), HOST)
    );
    let stored = keychain
        .get(&entry(AccountKind::Identity))
        .await
        .unwrap()
        .expect("an identity key in the keychain");
    let stored = owncord_crypto::IdentityKey::from_pkcs8_text(stored.expose_secret())
        .unwrap()
        .public()
        .to_base64();
    assert_eq!(a.unwrap().public, stored);
    assert_eq!(b.unwrap().public, stored);
}

/// With a pin store set, a session with an account gets its call security
/// on its own: the identity key is created in the keychain on first use and
/// reused by the next session, so peers see the same device.
#[tokio::test(start_paused = true)]
async fn the_identity_key_is_created_once_and_reused() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    h.set_peer_pins(PeerPinStore::in_memory());
    let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
    let mut p = params(&server, A);
    p.account = Some(account(&keychain));
    let sid = h.connect(p).await.unwrap();
    connected(&h, sid).await;
    until("security set", || h.join_voice(sid, ch(10)).is_ok()).await;
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    let stored_key = keychain
        .get(&entry(AccountKind::Identity))
        .await
        .unwrap()
        .expect("an identity key in the keychain");
    let first = load_identity(&keychain, uid(7), HOST).await.unwrap().public;
    assert_eq!(
        owncord_crypto::IdentityKey::from_pkcs8_text(stored_key.expose_secret())
            .unwrap()
            .public()
            .to_base64(),
        first
    );
    let connect_key = engine.directives().into_iter().find_map(|d| match d {
        VoiceDirective::Connect { security, .. } => Some(
            owncord_crypto::IdentityKey::from_pkcs8(security.identity.expose_pkcs8())
                .unwrap()
                .public()
                .to_base64(),
        ),
        _ => None,
    });
    assert_eq!(connect_key.as_deref(), Some(first.as_str()));
    h.shutdown().await;
}

/// A keychain that fails its first reads: the next ones reach the store.
struct LockedAtFirst {
    failures: AtomicUsize,
    store: KeyringBackend,
}

impl SecretBackend for LockedAtFirst {
    fn get(&self, account: &str) -> Result<Option<SecretString>, PlatformError> {
        let locked = self
            .failures
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
        if locked.is_ok() {
            return Err(PlatformError::Unavailable("locked"));
        }
        self.store.get(account)
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), PlatformError> {
        self.store.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), PlatformError> {
        self.store.delete(account)
    }
}

/// A join without a voice key loads it again, and says what the last load
/// ran into.
#[tokio::test(start_paused = true)]
async fn a_join_loads_the_voice_key_again_after_a_locked_keychain() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    h.set_peer_pins(PeerPinStore::in_memory());
    let keychain = Keychain::new(Arc::new(LockedAtFirst {
        failures: AtomicUsize::new(1),
        store: KeyringBackend::in_memory().unwrap(),
    }));
    let mut p = params(&server, A);
    p.account = Some(account(&keychain));
    let sid = h.connect(p).await.unwrap();
    connected(&h, sid).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(matches!(
        h.join_voice(sid, ch(10)),
        Err(ClientError::VoiceKey(IdentityError::Keychain))
    ));
    until("security set", || h.join_voice(sid, ch(10)).is_ok()).await;
    h.shutdown().await;
}

/// A keychain entry that does not parse is never replaced: voice stays off
/// (joins refused) and the entry is unchanged.
#[tokio::test(start_paused = true)]
async fn an_unreadable_identity_key_keeps_voice_off_and_the_entry() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    h.set_peer_pins(PeerPinStore::in_memory());
    let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
    keychain
        .set(
            &entry(AccountKind::Identity),
            SecretString::from("not-a-key"),
        )
        .await
        .unwrap();
    let mut p = params(&server, A);
    p.account = Some(account(&keychain));
    let sid = h.connect(p).await.unwrap();
    connected(&h, sid).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    for _ in 0..2 {
        assert!(matches!(
            h.join_voice(sid, ch(10)),
            Err(ClientError::VoiceKey(IdentityError::Unreadable))
        ));
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    assert_eq!(
        keychain
            .get(&entry(AccountKind::Identity))
            .await
            .unwrap()
            .unwrap()
            .expose_secret(),
        "not-a-key"
    );
    h.shutdown().await;
}

/// A live message reaches the alert queue tagged with its session; after
/// teardown starts nothing more of that session is queued.
#[tokio::test(start_paused = true)]
async fn live_messages_reach_the_alert_queue_until_teardown() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    let alerts = h.alerts();
    let id = 900;
    server.broadcast(
        "chat_message",
        json!({"id": id, "channel_id": 2, "user": {"id": 3, "username": "u3"},
            "content": "hello", "timestamp": "2026-12-16 00:00:00"}),
    );
    let mut seen = Vec::new();
    until("the alert", || {
        seen.extend(alerts.take_all());
        seen.iter().any(|(s, a)| {
            *s == sid && matches!(a, owncord_core::LiveAlert::Message(m) if m.id.get() == id)
        })
    })
    .await;
    let _ = h.teardown(sid, TeardownKind::SignOut).await;
    server.broadcast(
        "chat_message",
        json!({"id": 901, "channel_id": 2, "user": {"id": 3, "username": "u3"},
            "content": "after", "timestamp": "2026-12-16 00:00:00"}),
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(alerts.take_all().is_empty(), "the gate closed at teardown");
    h.shutdown().await;
}

// ── App voice wiring (D-59) ─────────────────────────────────────────────────

fn server_addr() -> owncord_transport::ServerAddr {
    owncord_transport::ServerAddr::parse(
        "https://chat.example.org:8443",
        owncord_transport::AddrPolicy::default(),
    )
    .unwrap()
}

/// The user's controls the engine got for `owner`'s call, in order.
fn controls_of(engine: &FakeVoiceEngine, owner: VoiceOwner) -> Vec<String> {
    engine
        .directives()
        .into_iter()
        .filter_map(|d| match d {
            VoiceDirective::SetMuted { owner: o, muted } if o == owner => {
                Some(format!("muted={muted}"))
            }
            VoiceDirective::SetDeafened { owner: o, deafened } if o == owner => {
                Some(format!("deafened={deafened}"))
            }
            VoiceDirective::SetPeerVolume {
                owner: o,
                user,
                volume,
            } if o == owner => Some(format!("volume {}={}", user.get(), volume.percent())),
            VoiceDirective::SetPeerVolumes { owner: o, volumes } if o == owner => {
                let all: Vec<_> = volumes
                    .iter()
                    .map(|(u, v)| format!("{}={}", u.get(), v.percent()))
                    .collect();
                Some(format!("volumes {}", all.join(" ")))
            }
            _ => None,
        })
        .collect()
}

fn connect_owners(engine: &FakeVoiceEngine) -> Vec<VoiceOwner> {
    engine
        .directives()
        .into_iter()
        .filter_map(|d| match d {
            VoiceDirective::Connect { owner, .. } => Some(owner),
            _ => None,
        })
        .collect()
}

/// Every control directive comes after the `Connect` of its call.
fn controls_follow_their_connect(engine: &FakeVoiceEngine) {
    let mut connected = Vec::new();
    for d in engine.directives() {
        match d {
            VoiceDirective::Connect { owner, .. } => connected.push(owner),
            VoiceDirective::SetMuted { owner, .. }
            | VoiceDirective::SetDeafened { owner, .. }
            | VoiceDirective::SetPeerVolumes { owner, .. }
            | VoiceDirective::SetPeerVolume { owner, .. } => {
                assert!(connected.contains(&owner), "a control before its Connect");
            }
            _ => {}
        }
    }
}

/// The client keeps the server of each live session in the map the engine
/// reads: added when the session starts, kept while its socket drops and
/// comes back, gone once it is torn down; a session it never held has
/// none, and one connected without a server (an in-process connector)
/// gets none.
#[tokio::test(start_paused = true)]
async fn the_server_map_follows_the_live_sessions() {
    let server = server();
    let (tx, rx) = output_channel();
    let engine = Arc::new(FakeVoiceEngine::new(tx));
    let servers = owncord_client::ServerMap::new();
    let client = Client::start_with_servers(
        engine.clone(),
        rx,
        ClientTimings::default(),
        Arc::clone(&servers),
        || {},
    )
    .unwrap();
    let h = client.handle();
    let mut p = params(&server, A);
    p.server = Some(server_addr());
    let sid = h.connect(p).await.unwrap();
    assert_eq!(
        servers.server(sid).unwrap().key().as_str(),
        "chat.example.org:8443"
    );
    let other = h.connect(params(&server, B)).await.unwrap();
    assert!(servers.server(other).is_none(), "no server named");
    connected(&h, sid).await;
    server.restart_notice(2, 1_000);
    tokio::time::sleep(Duration::from_millis(100)).await;
    server.restart_process(0);
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert!(
        servers.server(sid).is_some(),
        "kept while the socket is down"
    );
    connected(&h, sid).await;
    assert!(servers.server(sid).is_some(), "kept after the reconnect");
    let _ = h.teardown(sid, TeardownKind::SwitchServer).await;
    assert!(servers.server(sid).is_none(), "gone after teardown");
    assert!(servers.server(SessionId::new(999).unwrap()).is_none());
    h.shutdown().await;
}

/// Edge case (b): the user's mute, deafen and peer volumes reach the engine
/// right after each `Connect` and never before one: set before the first
/// join, they follow its `Connect`; a change while the call is held goes to
/// it at once; when the server restarts mid-call, the rejoin's `Connect`
/// is followed by the state as it is then.
#[tokio::test(start_paused = true)]
async fn the_users_controls_follow_every_connect() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.set_voice_muted(true);
    h.set_voice_deafened(true);
    h.set_peer_volume(sid, uid(8), owncord_voice_api::PeerVolume::new(50))
        .unwrap();
    h.set_peer_volume(sid, uid(9), owncord_voice_api::PeerVolume::new(150))
        .unwrap();
    // Back to the default: nothing to send for this peer.
    h.set_peer_volume(sid, uid(9), owncord_voice_api::PeerVolume::DEFAULT)
        .unwrap();
    assert!(engine.directives().is_empty(), "nothing before a call");
    h.join_voice(sid, ch(10)).unwrap();
    until("held", || connects(&engine) == 1).await;
    let first = connect_owners(&engine)[0];
    assert_eq!(
        controls_of(&engine, first),
        ["muted=true", "deafened=true", "volumes 8=50"]
    );
    h.set_voice_muted(false);
    assert_eq!(
        controls_of(&engine, first).last().map(String::as_str),
        Some("muted=false")
    );

    server.restart_notice(2, 1_000);
    tokio::time::sleep(Duration::from_millis(100)).await;
    server.restart_process(0);
    until("rejoined", || connects(&engine) == 2).await;
    let second = connect_owners(&engine)[1];
    assert_ne!(first, second);
    assert_eq!(
        controls_of(&engine, second),
        ["muted=false", "deafened=true", "volumes 8=50"]
    );
    controls_follow_their_connect(&engine);
    assert!(matches!(
        h.set_peer_volume(
            SessionId::new(999).unwrap(),
            uid(8),
            owncord_voice_api::PeerVolume::DEFAULT
        ),
        Err(ClientError::NoSession)
    ));
    h.shutdown().await;
}

/// Controls the engine refused as busy are kept one per kind and call (the
/// latest), handed over in order behind the call's `Connect`.
#[tokio::test(start_paused = true)]
async fn refused_controls_are_kept_once_each_and_in_order() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let owner = connect_owners(&engine)[0];
    let before = controls_of(&engine, owner).len();
    engine.set_busy(true);
    for muted in [true, false, true] {
        h.set_voice_muted(muted);
    }
    for percent in [10, 20, 30] {
        h.set_peer_volume(sid, uid(8), owncord_voice_api::PeerVolume::new(percent))
            .unwrap();
    }
    engine.set_busy(false);
    until("handed over", || controls_of(&engine, owner).len() > before).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        controls_of(&engine, owner)[before..],
        ["muted=true", "volume 8=30"]
    );
    h.shutdown().await;
}

/// An engine that takes a `Connect`, then reports busy until `set_busy`
/// clears it: the controls that follow are kept and handed over later.
struct BusyAfterConnect(Arc<FakeVoiceEngine>);

impl VoiceEngine for BusyAfterConnect {
    fn submit(&self, d: VoiceDirective) -> Result<(), EngineBusy> {
        let connect = matches!(d, VoiceDirective::Connect { .. });
        let taken = self.0.submit(d);
        if connect && taken.is_ok() {
            self.0.set_busy(true);
        }
        taken
    }

    fn devices(&self) -> Vec<DeviceInfo> {
        self.0.devices()
    }

    fn close(&self) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>> {
        self.0.close()
    }
}

/// Whether an engine that starts each call muted and deafened (D-59) would
/// capture for `owner` after the directives it took: only once it was
/// told both unmuted and undeafened.
fn would_capture(engine: &FakeVoiceEngine, owner: VoiceOwner) -> bool {
    let (mut muted, mut deafened) = (true, true);
    for c in controls_of(engine, owner) {
        match c.as_str() {
            "muted=true" => muted = true,
            "muted=false" => muted = false,
            "deafened=true" => deafened = true,
            "deafened=false" => deafened = false,
            _ => {}
        }
    }
    !muted && !deafened
}

/// The engine takes a call's `Connect` and then refuses the controls that
/// follow: an unmuted user's call captures only once the kept unmute is
/// handed over, and a muted user's call never does.
#[tokio::test(start_paused = true)]
async fn controls_refused_after_connect_keep_the_call_muted_until_handed_over() {
    for user_muted in [false, true] {
        let server = server();
        let (tx, rx) = output_channel();
        let fake = Arc::new(FakeVoiceEngine::new(tx));
        let engine = Arc::new(BusyAfterConnect(Arc::clone(&fake)));
        let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
        let h = client.handle();
        h.set_voice_muted(user_muted);
        let _sid = held(&server, &h).await;
        let owner = connect_owners(&fake)[0];
        assert!(controls_of(&fake, owner).is_empty(), "refused as busy");
        assert!(!would_capture(&fake, owner));
        fake.set_busy(false);
        until("controls handed over", || {
            controls_of(&fake, owner).len() >= 2
        })
        .await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(would_capture(&fake, owner), !user_muted);
        controls_follow_their_connect(&fake);
        h.shutdown().await;
    }
}

/// Volumes belong to the server: every later session on it starts its calls
/// with them, and a session on another server does not see them.
#[tokio::test(start_paused = true)]
async fn volumes_are_kept_for_the_server_across_sessions() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let store = Arc::new(owncord_client::PeerVolumeStore::default());
    h.set_peer_volumes(Arc::clone(&store));
    let on = |host: &str| {
        let mut p = params(&server, A);
        p.server = Some(
            owncord_transport::ServerAddr::parse(host, owncord_transport::AddrPolicy::default())
                .unwrap(),
        );
        p
    };
    let sid = h.connect(on("https://a.example.org")).await.unwrap();
    connected(&h, sid).await;
    let volume = owncord_voice_api::PeerVolume::new(40);
    h.set_peer_volume(sid, uid(8), volume).unwrap();
    // So does how loud their music plays; a screen's sound does not.
    let of = |sound| SoundSource {
        user: uid(8),
        sound,
    };
    let quiet = owncord_voice_api::PeerVolume::new(15).into();
    h.set_shared_sound(sid, of(SharedSound::Music), quiet);
    h.set_shared_sound(sid, of(SharedSound::Stream), quiet);
    let _ = h.teardown(sid, TeardownKind::SignOut).await;
    ack_ended(&h);
    assert_eq!(
        h.peer_sound(sid, uid(8)),
        owncord_client::PeerSound::DEFAULT,
        "the session is gone"
    );

    let sid = h.connect(on("https://a.example.org")).await.unwrap();
    connected(&h, sid).await;
    let sound = |muted| owncord_client::PeerSound { volume, muted };
    assert_eq!(h.peer_sound(sid, uid(8)), sound(false));
    assert_eq!(h.shared_sound(sid, of(SharedSound::Music)), quiet);
    let saved = store.server("a.example.org");
    assert_eq!(saved.music(uid(8)), quiet);
    // A mute on this device plays nothing and keeps the volume.
    h.set_peer_muted(sid, uid(8), true).unwrap();
    assert_eq!(h.peer_sound(sid, uid(8)), sound(true));
    assert_eq!(sound(true).heard().percent(), 0);
    h.set_peer_muted(sid, uid(8), false).unwrap();
    assert_eq!(h.peer_sound(sid, uid(8)), sound(false));
    // Someone turned down to nothing is heard again too.
    let silent = owncord_voice_api::PeerVolume::new(0);
    h.set_peer_volume(sid, uid(9), silent).unwrap();
    h.set_peer_muted(sid, uid(9), false).unwrap();
    assert_eq!(
        h.peer_sound(sid, uid(9)),
        owncord_client::PeerSound::DEFAULT
    );
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("held", || connects(&engine) == 1).await;
    let owner = connect_owners(&engine)[0];
    assert!(controls_of(&engine, owner).contains(&"volumes 8=40".to_owned()));
    // An import during the call is heard in it.
    let theirs = owncord_persist::SavedVolume {
        user: 12,
        percent: 30,
        muted: false,
    };
    let file = owncord_persist::PeerVolumeFile {
        servers: [("a.example.org".to_owned(), vec![theirs])].into(),
        ..Default::default()
    };
    assert_eq!(store.import(&file), 1);
    h.peer_volumes_imported();
    until("the imported volume", || {
        controls_of(&engine, owner).contains(&"volumes 12=30 8=40".to_owned())
    })
    .await;
    let _ = h.teardown(sid, TeardownKind::SignOut).await;
    ack_ended(&h);

    let other = h.connect(on("https://b.example.org")).await.unwrap();
    assert_eq!(
        h.peer_sound(other, uid(8)),
        owncord_client::PeerSound::DEFAULT
    );
    h.shutdown().await;
}

/// The notices waiting for the UI.
fn notices(h: &ClientHandle) -> Vec<VoiceNotice> {
    let mut rx = h.take_voice_notices().expect("taken once");
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

fn refused(session: SessionId, channel: i64, code: Option<WsErrorCode>) -> VoiceNotice {
    VoiceNotice::JoinRefused {
        session,
        channel: ch(channel),
        code,
    }
}

fn disconnected(session: SessionId, channel: i64, end: CallEnd) -> VoiceNotice {
    VoiceNotice::Disconnected {
        session,
        channel: ch(channel),
        end,
    }
}

/// A refused join tells the user why, once; the answer to a join this
/// client no longer waits for says nothing.
#[tokio::test(start_paused = true)]
async fn a_refused_join_is_told_with_its_reason() {
    let server = server();
    server.script(|s| s.hold_voice_tokens = true);
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    let old = h.join_voice(sid, ch(10)).unwrap();
    let new = h.join_voice(sid, ch(11)).unwrap();
    for request in [old, new, new] {
        h.voice().on_signal(
            sid,
            VoiceSignal::JoinFailed {
                request,
                code: Some(WsErrorCode::ChannelFull),
                sent: true,
            },
        );
    }
    assert_eq!(*h.call_status().borrow(), CallStatus::Idle);
    assert_eq!(
        notices(&h),
        [refused(sid, 11, Some(WsErrorCode::ChannelFull))]
    );
    h.shutdown().await;
}

/// A kick (the `voice_leave` broadcast, then `voice_disconnected`) is told
/// once; one that comes late, about a channel left since, neither ends the
/// new call nor is told.
#[tokio::test(start_paused = true)]
async fn a_kick_is_told_once_and_a_late_one_keeps_the_new_call() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let voice = h.voice();
    let kick = |channel| VoiceSignal::Disconnected {
        channel: Some(ch(channel)),
        end: CallEnd::Moderator,
    };
    voice.on_signal(sid, kick(12));
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(_)));
    voice.on_signal(
        sid,
        VoiceSignal::Left {
            channel: ch(10),
            user: uid(7),
        },
    );
    voice.on_signal(sid, kick(10));
    voice.on_signal(sid, kick(10));
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert_eq!(notices(&h), [disconnected(sid, 10, CallEnd::Moderator)]);
    h.shutdown().await;
}

/// What the engine says about devices reaches the user, for the held call
/// only; a device that works again is not worth a notice.
#[tokio::test(start_paused = true)]
async fn device_trouble_of_the_held_call_is_told() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let stale = VoiceOwner {
        join_attempt: JoinAttempt(999),
        ..owner
    };
    let device = |status| {
        VoiceOutputKind::Device(DeviceReport {
            kind: DeviceKind::AudioInput,
            status,
        })
    };
    for (owner, kind) in [
        (stale, device(DeviceStatus::Failed)),
        (owner, device(DeviceStatus::Missing)),
        (owner, device(DeviceStatus::Working)),
        (owner, VoiceOutputKind::Error(VoiceError::Microphone)),
    ] {
        engine.emit(VoiceOutput { owner, kind }).await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        notices(&h),
        [
            VoiceNotice::Device(DeviceReport {
                kind: DeviceKind::AudioInput,
                status: DeviceStatus::Missing,
            }),
            VoiceNotice::MicrophoneNotSent,
        ]
    );
    h.shutdown().await;
}

/// A peer's own ring goes to the engine for the held call. One a busy
/// engine refuses is dropped: no resync is asked for it.
#[tokio::test(start_paused = true)]
async fn a_peers_ring_reaches_the_engine_and_is_never_owed() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let _sid = held(&server, &h).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let asked = || {
        h.voice()
            .counters()
            .resyncs_asked
            .load(std::sync::atomic::Ordering::SeqCst)
    };
    let before = asked();
    let _ = engine.take_directives();
    let rings = || {
        engine
            .directives()
            .into_iter()
            .filter_map(|d| match d {
                VoiceDirective::Signal {
                    event: VoiceInboundEvent::Speaking { user, speaking },
                    ..
                } => Some((user.get(), speaking)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let ring = |speaking: serde_json::Value| {
        server.inject(
            &json!({"type": "voice_speaking", "payload": {"user_id": 2, "speaking": speaking}})
                .to_string(),
        );
    };
    ring(json!(true));
    ring(json!(null));
    until("both rings", || rings().len() == 2).await;
    assert_eq!(rings(), [(2, Some(true)), (2, None)]);
    engine.set_busy(true);
    ring(json!(true));
    tokio::time::sleep(Duration::from_secs(5)).await;
    engine.set_busy(false);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(rings().len(), 2, "dropped");
    assert_eq!(asked(), before);
    h.shutdown().await;
}

/// A `Disconnect` kept for a busy engine drops the kept controls of its own
/// call only: after a leave and a join while the engine is full, it gets
/// the old call's `Disconnect`, then the new call's `Connect` and controls,
/// in that order, and none of the old call's controls.
#[tokio::test(start_paused = true)]
async fn a_kept_disconnect_drops_only_its_own_calls_controls() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(a) = h.ownership(sid) else {
        panic!("held")
    };
    let _ = engine.take_directives();
    engine.set_busy(true);
    // Kept for call A, then dropped by A's Disconnect.
    h.set_voice_muted(true);
    h.set_peer_volume(sid, uid(8), owncord_voice_api::PeerVolume::new(40))
        .unwrap();
    h.join_voice(sid, ch(11)).unwrap();
    until(
        "held in 11",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(11)),
    )
    .await;
    let CallOwnership::HeldHere(b) = h.ownership(sid) else {
        panic!("held")
    };
    assert!(
        engine.directives().is_empty(),
        "the busy engine took nothing"
    );
    engine.set_busy(false);
    until("B's controls", || controls_of(&engine, b).len() >= 3).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let d = engine.directives();
    assert!(
        matches!(&d[0], VoiceDirective::Disconnect { owner, .. } if *owner == a),
        "{d:?}"
    );
    assert!(
        matches!(&d[1], VoiceDirective::Connect { owner, .. } if *owner == b),
        "{d:?}"
    );
    assert!(controls_of(&engine, a).is_empty(), "{d:?}");
    assert_eq!(
        controls_of(&engine, b),
        ["muted=true", "deafened=false", "volumes 8=40"]
    );
    let calls = d
        .iter()
        .filter(|d| !matches!(d, VoiceDirective::Signal { .. }))
        .count();
    assert_eq!(calls, 5, "{d:?}");
    h.shutdown().await;
}

fn self_frames(server: &FakeServer) -> Vec<String> {
    server
        .client_frames_of_any(A, &["voice_mute", "voice_deafen"])
        .into_iter()
        .map(|f| {
            let key = if f["type"] == "voice_mute" {
                "muted"
            } else {
                "deafened"
            };
            format!("{key}={}", f["payload"][key])
        })
        .collect()
}

/// The user's own mute and deafen reach the server only while a call is
/// held: toggles out of a call send nothing; a join restates what differs
/// from the server's fresh row; toggles in the call go out at once.
#[tokio::test(start_paused = true)]
async fn own_mute_and_deafen_reach_the_server_while_in_a_call() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_muted(true);
    h.set_voice_muted(false);
    h.set_voice_muted(true);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(self_frames(&server).is_empty(), "no call, no frame");
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("restated", || !self_frames(&server).is_empty()).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        self_frames(&server),
        ["muted=true"],
        "a fresh row is unmuted: only the mute"
    );
    h.set_voice_deafened(true);
    h.set_voice_muted(false);
    until("sent", || self_frames(&server).len() == 3).await;
    assert_eq!(
        self_frames(&server),
        ["muted=true", "deafened=true", "muted=false"]
    );
    h.leave_voice(sid);
    h.set_voice_deafened(false);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(self_frames(&server).len(), 3, "left: nothing more");
    h.shutdown().await;
}

fn own_row(deafened: bool, server_deafened: bool) -> VoiceStateRow {
    VoiceStateRow {
        channel_id: ch(10),
        user_id: uid(7),
        muted: false,
        deafened,
        server_muted: false,
        server_deafened,
        camera: false,
        screenshare: false,
    }
}

/// Edge case 1: the user deafens while the call's media reconnects and
/// the frame cannot be written. The engine gets the deafen at once and the
/// panel still shows the call reconnecting; the server learns it from the
/// restate after the next roster shows its row out of date, once, and a
/// moderator's deafen is never restated as the user's own.
#[tokio::test(start_paused = true)]
async fn a_deafen_while_the_call_reconnects_reaches_the_server_after_the_roster() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let status = h.call_status();
    engine
        .emit(VoiceOutput {
            owner,
            kind: VoiceOutputKind::State(EngineState::Reconnecting),
        })
        .await
        .unwrap();
    until("reconnecting", || {
        matches!(&*status.borrow(), CallStatus::Held { media, .. }
            if media.state == Some(EngineState::Reconnecting))
    })
    .await;
    // The session cannot take the frame: it is lost.
    fill_commands(&h, sid);
    h.set_voice_deafened(true);
    assert_eq!(
        controls_of(&engine, owner).last().map(String::as_str),
        Some("deafened=true"),
        "the engine has it at once"
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(server.client_frames_of(A, "voice_deafen").is_empty());
    // The roster after the reconnect still shows the row undeafened.
    let voice = h.voice();
    voice.on_signal(
        sid,
        VoiceSignal::Ready {
            me: uid(7),
            roster: vec![own_row(false, false)],
            after_restart: false,
            complete: true,
            away: Duration::ZERO,
        },
    );
    until("restated", || {
        !server.client_frames_of(A, "voice_deafen").is_empty()
    })
    .await;
    // The echo of that frame: nothing more to restate.
    voice.on_signal(
        sid,
        VoiceSignal::Ready {
            me: uid(7),
            roster: vec![own_row(true, false)],
            after_restart: false,
            complete: true,
            away: Duration::ZERO,
        },
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    let frames = server.client_frames_of(A, "voice_deafen");
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0]["payload"]["deafened"], true);
    assert!(matches!(&*status.borrow(), CallStatus::Held { media, .. }
        if media.state == Some(EngineState::Reconnecting)));
    // A moderator deafened the user, who undeafens: the engine follows,
    // the server is not asked to lift the moderator's deafen.
    voice.on_signal(
        sid,
        VoiceSignal::Ready {
            me: uid(7),
            roster: vec![own_row(true, true)],
            after_restart: false,
            complete: true,
            away: Duration::ZERO,
        },
    );
    h.set_voice_deafened(false);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(server.client_frames_of(A, "voice_deafen").len(), 1);
    h.shutdown().await;
}

/// A `ready` whose roster could not be read in full and does not list the
/// user says nothing about the call held here. The engine hears of it all the
/// same: who else is not in it has left.
#[tokio::test(start_paused = true)]
async fn an_incomplete_roster_does_not_end_the_call() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let row = |user: i64| -> VoiceStateRow {
        serde_json::from_value(json!({"channel_id": 10, "user_id": user, "username": "u"})).unwrap()
    };
    let ready = |complete, roster| VoiceSignal::Ready {
        me: uid(7),
        roster,
        after_restart: false,
        complete,
        away: Duration::ZERO,
    };
    h.voice().on_signal(sid, VoiceSignal::State(row(2)));
    h.voice().on_signal(sid, VoiceSignal::State(row(9)));
    engine.take_directives();
    h.voice().on_signal(sid, ready(false, vec![row(2)]));
    let told = engine.take_directives();
    let roster = told.iter().find_map(|d| match d {
        VoiceDirective::Signal { event, .. } => Some(event),
        _ => None,
    });
    assert!(
        matches!(roster, Some(VoiceInboundEvent::Roster { participants, .. })
            if participants.iter().map(|p| p.user).eq([uid(2)]))
    );
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(_)));
    h.voice().on_signal(sid, ready(true, Vec::new()));
    assert_eq!(h.ownership(sid), CallOwnership::None);
    h.shutdown().await;
}

/// The first sign-in's deadline is for a server that does not answer: one
/// whose answer cannot be read is asked again for as long as it takes.
#[tokio::test(start_paused = true)]
async fn an_unreadable_first_answer_is_not_a_sign_in_timeout() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let unreadable = || {
        server.script(|s| {
            s.auth_ok_patch = Some(json!({"user": 5}));
            s.patches_are_wrong = true;
        });
    };
    unreadable();
    let mut p = params(&server, A);
    p.first_sign_in = true;
    let sid = h.connect(p).await.unwrap();
    for _ in 0..600 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        unreadable();
    }
    server.script(|s| s.auth_ok_patch = None);
    connected(&h, sid).await;
    h.shutdown().await;
}

/// Voice settings reach the engine as they change, in a call or not; what
/// a full engine refused is sent again at its latest value.
#[tokio::test(start_paused = true)]
async fn audio_settings_reach_the_engine_as_they_change() {
    let (client, engine) = start(ClientTimings::default());
    let settings = client.handle().settings();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        engine.take_directives().is_empty(),
        "defaults on both sides"
    );
    let volume = |v| settings.set(registry::INPUT_VOLUME, SettingValue::Int(v));
    volume(150).unwrap();
    let mic = DeviceSelection {
        input: Some(DeviceId(Arc::from("mic-1"))),
        ..DeviceSelection::default()
    };
    settings.set_voice(&mic).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let sent = engine.take_directives();
    assert!(
        matches!(&sent[..], [VoiceDirective::SetDevices(d), VoiceDirective::SetProcessing(p)]
            if *d == mic && p.input_volume.percent() == 150),
        "{sent:?}"
    );
    engine.set_busy(true);
    for v in [10, 20, 30] {
        volume(v).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    engine.set_busy(false);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let sent = engine.take_directives();
    assert!(
        matches!(&sent[..], [VoiceDirective::SetProcessing(p)] if p.input_volume.percent() == 30),
        "{sent:?}"
    );
    client.handle().shutdown().await;
}

/// Saved devices that load before the client's tasks first run reach the
/// engine before it watches the microphone, so it opens on the saved one.
#[tokio::test(start_paused = true)]
async fn a_saved_microphone_is_told_before_it_is_watched() {
    let (client, engine) = start(ClientTimings::default());
    let mic = DeviceSelection {
        input: Some(DeviceId(Arc::from("mic-1"))),
        ..DeviceSelection::default()
    };
    client.handle().settings().set_voice(&mic).unwrap();
    let _watch = client.handle().watch_microphone();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let sent = engine.take_directives();
    assert!(
        matches!(&sent[..], [VoiceDirective::SetDevices(d), VoiceDirective::WatchMicrophone(true)]
            if *d == mic),
        "{sent:?}"
    );
    client.handle().shutdown().await;
}

/// The microphone is watched from the first watcher to the last, and the
/// engine learns it once even when it was full.
#[tokio::test(start_paused = true)]
async fn the_microphone_is_watched_until_the_last_watcher_is_gone() {
    let (client, engine) = start(ClientTimings::default());
    let wait = || tokio::time::sleep(Duration::from_secs(2));
    engine.set_busy(true);
    let (one, two) = (
        client.handle().watch_microphone(),
        client.handle().watch_microphone(),
    );
    wait().await;
    engine.set_busy(false);
    wait().await;
    drop(one);
    wait().await;
    let sent = engine.take_directives();
    assert!(
        matches!(sent[..], [VoiceDirective::WatchMicrophone(true)]),
        "{sent:?}"
    );
    assert_eq!(two.level(), None);
    let level = MicLevel {
        level_db: -30.0,
        threshold_db: Some(-40.0),
        open: true,
    };
    engine.set_mic_level(Some(level));
    assert_eq!(two.level(), Some(level));
    // A busy engine's queue does not hold up push-to-talk.
    engine.set_busy(true);
    let up = TalkGate::Released { delay_ms: 20 };
    client.handle().set_talk(up);
    assert_eq!(engine.talk(), up);
    engine.set_busy(false);
    drop(two);
    wait().await;
    let sent = engine.take_directives();
    assert!(
        matches!(sent[..], [VoiceDirective::WatchMicrophone(false)]),
        "{sent:?}"
    );
    client.handle().shutdown().await;
}

/// The call status follows a join from the click to the engine's states
/// and errors, for the held call only.
#[tokio::test(start_paused = true)]
async fn the_call_status_follows_the_join_and_the_engine() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    let status = h.call_status();
    server.script(|s| s.hold_voice_tokens = true);
    h.join_voice(sid, ch(10)).unwrap();
    assert_eq!(
        *status.borrow(),
        CallStatus::Joining {
            session: sid,
            channel: ch(10),
            moved: false,
            resumes: Default::default(),
        },
        "from the click"
    );
    until("joined on the server", || {
        server.call_of_token(A) == Some(10)
    })
    .await;
    server.release_voice_tokens();
    until("held", || {
        matches!(&*status.borrow(), CallStatus::Held { .. })
    })
    .await;
    let CallStatus::Held { owner, media, .. } = status.borrow().clone() else {
        panic!("held")
    };
    assert_eq!(media, CallMedia::default(), "nothing reported yet");
    let out = |kind| VoiceOutput { owner, kind };
    engine
        .emit(out(VoiceOutputKind::State(EngineState::Connected {
            secured: true,
        })))
        .await
        .unwrap();
    engine
        .emit(out(VoiceOutputKind::Speaking(Arc::from([uid(2), uid(7)]))))
        .await
        .unwrap();
    until(
        "speaking",
        || matches!(&*status.borrow(), CallStatus::Held { media, .. } if media.speaking[..] == [uid(2), uid(7)]),
    )
    .await;
    assert!(
        matches!(&*status.borrow(), CallStatus::Held { media, .. } if media.own_speaking),
        "7 is this user"
    );
    // An output of another call changes nothing.
    let stale = VoiceOwner {
        join_attempt: JoinAttempt(999),
        ..owner
    };
    engine
        .emit(VoiceOutput {
            owner: stale,
            kind: VoiceOutputKind::Error(VoiceError::HeldElsewhere),
        })
        .await
        .unwrap();
    engine
        .emit(out(VoiceOutputKind::Error(VoiceError::Connect)))
        .await
        .unwrap();
    until("the error shows", || {
        matches!(&*status.borrow(), CallStatus::Held { media, .. }
            if media.was_connected && media.error == Some(VoiceError::Connect))
    })
    .await;
    // The engine gives up: the call is over, and the notice says why.
    engine
        .emit(out(VoiceOutputKind::State(EngineState::Disconnected(
            DisconnectReason::ConnectionLost,
        ))))
        .await
        .unwrap();
    until("idle", || *status.borrow() == CallStatus::Idle).await;
    let failed = VoiceNotice::Failed {
        session: sid,
        channel: ch(10),
        error: VoiceError::Connect,
        was_connected: true,
    };
    assert_eq!(notices(&h), [failed]);
    h.shutdown().await;
}

/// A socket that comes back by replay gets no roster: a mute the user set
/// while it was down, which core could not write, is restated on the
/// resume.
#[tokio::test(start_paused = true)]
async fn a_mute_while_the_socket_is_down_is_restated_on_a_replay_resume() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(self_frames(&server).is_empty());
    server.cut_token(A);
    h.set_voice_muted(true);
    tokio::time::sleep(Duration::from_secs(1)).await;
    connected(&h, sid).await;
    until("restated", || {
        self_frames(&server).contains(&"muted=true".to_owned())
    })
    .await;
    assert_eq!(server.auth_count(), 2);
    assert_eq!(self_frames(&server), ["muted=true"]);
    assert_eq!(
        server.client_frames_of(A, "voice_join").len(),
        1,
        "resumed, not rejoined"
    );
    h.shutdown().await;
}

/// Own-state frames keep to the server's budget of two per kind per
/// second: a third waits for the window and then carries the latest value;
/// a change undone before then sends nothing.
#[tokio::test(start_paused = true)]
async fn own_state_frames_keep_to_the_servers_budget() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let _sid = held(&server, &h).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.set_voice_muted(true);
    h.set_voice_muted(false);
    h.set_voice_muted(true);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(self_frames(&server), ["muted=true", "muted=false"]);
    until("paced", || self_frames(&server).len() == 3).await;
    assert_eq!(self_frames(&server)[2], "muted=true");
    // Two more changes in a fresh window, then one undone before the next.
    tokio::time::sleep(Duration::from_secs(2)).await;
    h.set_voice_muted(false);
    h.set_voice_muted(true);
    h.set_voice_muted(false);
    h.set_voice_muted(true);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        self_frames(&server)[3..],
        ["muted=false", "muted=true"],
        "the server already has the latest"
    );
    h.shutdown().await;
}

fn moderated(
    muted: bool,
    deafened: bool,
    server_muted: bool,
    server_deafened: bool,
) -> VoiceStateRow {
    VoiceStateRow {
        muted,
        server_muted,
        ..own_row(deafened, server_deafened)
    }
}

/// A moderator's mute reaches the engine and its lift restores the user's
/// own mute: the mic opens only for a user who had not muted.
#[tokio::test(start_paused = true)]
async fn a_moderator_mute_holds_the_engine_until_lifted() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let voice = h.voice();
    let last_mute = || {
        controls_of(&engine, owner)
            .into_iter()
            .rfind(|c| c.starts_with("muted="))
    };
    voice.on_signal(
        sid,
        VoiceSignal::State(moderated(false, false, true, false)),
    );
    assert_eq!(last_mute().as_deref(), Some("muted=true"), "moderator mute");
    // The user's unmute is not the server's to take while it holds.
    h.set_voice_muted(false);
    assert_eq!(last_mute().as_deref(), Some("muted=true"));
    voice.on_signal(
        sid,
        VoiceSignal::State(moderated(false, false, false, false)),
    );
    assert_eq!(last_mute().as_deref(), Some("muted=false"), "lifted: open");

    // A user who muted first stays muted through the lift.
    h.set_voice_muted(true);
    voice.on_signal(sid, VoiceSignal::State(moderated(true, false, true, false)));
    let before = controls_of(&engine, owner).len();
    voice.on_signal(
        sid,
        VoiceSignal::State(moderated(true, false, false, false)),
    );
    assert_eq!(last_mute().as_deref(), Some("muted=true"));
    assert_eq!(
        controls_of(&engine, owner).len(),
        before,
        "nothing to change"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !self_frames(&server).contains(&"muted=false".to_owned()),
        "never asks the server to lift a moderator's mute"
    );
    h.shutdown().await;
}

/// A moderator's deafen reaches the engine; its lift, which also clears
/// the row's own deafen, keeps a deafen the user set before and restates
/// it to the server.
#[tokio::test(start_paused = true)]
async fn a_moderator_deafen_lift_keeps_the_users_own_deafen() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let voice = h.voice();
    voice.on_signal(sid, VoiceSignal::State(moderated(false, false, true, true)));
    let controls = controls_of(&engine, owner);
    assert!(
        controls.ends_with(&["muted=true".to_owned(), "deafened=true".to_owned()]),
        "{controls:?}"
    );
    // The lift with the user's own state undeafened: the engine opens.
    voice.on_signal(
        sid,
        VoiceSignal::State(moderated(false, false, false, false)),
    );
    let controls = controls_of(&engine, owner);
    assert!(
        controls.ends_with(&["muted=false".to_owned(), "deafened=false".to_owned()]),
        "{controls:?}"
    );

    h.set_voice_deafened(true);
    until("deafen sent", || {
        self_frames(&server).contains(&"deafened=true".to_owned())
    })
    .await;
    voice.on_signal(sid, VoiceSignal::State(moderated(false, true, true, true)));
    voice.on_signal(
        sid,
        VoiceSignal::State(moderated(false, false, false, false)),
    );
    assert_eq!(
        controls_of(&engine, owner)
            .into_iter()
            .rfind(|c| c.starts_with("deafened=")),
        Some("deafened=true".to_owned()),
        "the user's own deafen holds"
    );
    until("restated", || {
        self_frames(&server)
            .iter()
            .filter(|f| *f == "deafened=true")
            .count()
            == 2
    })
    .await;
    h.shutdown().await;
}

/// A join of another channel keeps showing the held call until the server
/// takes the user over, and never shows idle.
#[tokio::test(start_paused = true)]
async fn a_switch_to_another_channel_never_shows_idle() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let mut status = h.call_status();
    status.borrow_and_update();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let recorder = tokio::spawn(async move {
        while status.changed().await.is_ok() {
            let s = status.borrow_and_update().clone();
            log.lock().unwrap().push(s);
        }
    });
    h.join_voice(sid, ch(11)).unwrap();
    assert!(matches!(&*h.call_status().borrow(),
        CallStatus::Held { owner, .. } if owner.channel == ch(10)));
    until("held in 11", || {
        matches!(&*h.call_status().borrow(), CallStatus::Held { owner, .. } if owner.channel == ch(11))
    })
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    recorder.abort();
    let seen = seen.lock().unwrap().clone();
    assert!(!seen.is_empty());
    assert!(!seen.contains(&CallStatus::Idle), "{seen:?}");
    h.shutdown().await;
}

/// Each token asks core for a voice resync, so the roster records the
/// user's own row whichever of the token and the row came first.
#[tokio::test(start_paused = true)]
async fn every_token_asks_for_a_voice_resync() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    h.join_voice(sid, ch(11)).unwrap();
    until(
        "held in 11",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(11)),
    )
    .await;
    let owners = connect_owners(&engine);
    assert_eq!(owners.len(), 2);
    until("a resync per call", || {
        owners.iter().all(|owner| {
            engine.directives().iter().any(|d| {
                matches!(d, VoiceDirective::Signal { owner: o, event: VoiceInboundEvent::Resync { .. } }
                    if o == owner)
            })
        })
    })
    .await;
    assert!(h.voice().counters().resyncs_asked.load(Ordering::SeqCst) >= 2);
    h.shutdown().await;
}

/// Frames the budget held back in one call never go out for the next:
/// after a move, the new call's own state is compared afresh (here its
/// fresh row already matches), and after a leave nothing goes out.
#[tokio::test(start_paused = true)]
async fn held_back_frames_follow_the_current_call_only() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.set_voice_muted(true);
    h.set_voice_muted(false);
    h.set_voice_muted(true);
    h.join_voice(sid, ch(11)).unwrap();
    h.set_voice_muted(false);
    until(
        "held in 11",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(11)),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        self_frames(&server),
        ["muted=true", "muted=false"],
        "the held mute was the old call's"
    );

    // Held back again, then left: nothing more.
    tokio::time::sleep(Duration::from_secs(2)).await;
    h.set_voice_deafened(true);
    h.set_voice_deafened(false);
    h.set_voice_deafened(true);
    h.leave_voice(sid);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        self_frames(&server)[2..],
        ["deafened=true", "deafened=false"],
        "nothing after the leave"
    );
    h.shutdown().await;
}

/// A moderator's lift that reaches the orchestrator only in a resync
/// roster restates the user's own state, as one in a `voice_state` does.
#[tokio::test(start_paused = true)]
async fn a_moderator_lift_in_a_resync_restates_the_users_own_state() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let voice = h.voice();
    let resync = |row: VoiceStateRow| VoiceSignal::Resync {
        roster: vec![row],
        announces: Vec::new(),
        watching: Arc::default(),
        lost: false,
    };
    let count = |f: &str| self_frames(&server).iter().filter(|x| *x == f).count();
    h.set_voice_muted(true);
    h.set_voice_muted(false);
    until("told unmuted", || count("muted=false") == 1).await;
    voice.on_signal(sid, VoiceSignal::State(moderated(true, false, true, false)));
    voice.on_signal(sid, resync(moderated(true, false, false, false)));
    until("mute restated", || count("muted=false") == 2).await;

    h.set_voice_deafened(true);
    h.set_voice_deafened(false);
    until("told undeafened", || count("deafened=false") == 1).await;
    voice.on_signal(sid, VoiceSignal::State(moderated(true, true, true, true)));
    voice.on_signal(sid, resync(moderated(true, true, false, false)));
    until("deafen restated", || count("deafened=false") == 2).await;
    h.shutdown().await;
}

/// A key not seen before is told once per key. Confirming the one the user
/// was shown has the call check it again; the key in the call is never
/// forgotten, and what was known about a peer goes when they leave.
#[tokio::test(start_paused = true)]
async fn a_changed_key_is_told_once_and_confirmed_for_the_call() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let key = || {
        let key = owncord_crypto::IdentityKey::generate().unwrap();
        key.public().to_base64()
    };
    let (old, new) = (key(), key());
    // What the engine does with a second key of someone already known.
    assert_eq!(h.confirm_peer_key(sid, uid(8), &old).await, KeyChange::Done);
    let peer = |trust, key: &str| {
        VoiceOutputKind::Peer(PeerSecurity {
            user: uid(8),
            trust,
            safety_number: Some(Arc::from("0000")),
            key: Some(Arc::from(key)),
        })
    };
    let peer_now = || match &*h.call_status().borrow() {
        CallStatus::Held { media, .. } => media.peers.get(&uid(8)).map(|p| p.trust),
        _ => None,
    };
    for kind in [
        peer(PeerTrust::Verified, &old),
        peer(PeerTrust::NewDevice, &new),
        peer(PeerTrust::Verified, &old),
        peer(PeerTrust::NewDevice, &new),
    ] {
        engine.emit(VoiceOutput { owner, kind }).await.unwrap();
    }
    until("checked", || peer_now() == Some(PeerTrust::NewDevice)).await;

    assert_eq!(h.confirm_peer_key(sid, uid(8), &new).await, KeyChange::Done);
    let rechecks = engine.directives().into_iter().filter(
        |d| matches!(d, VoiceDirective::PinsChanged { owner: o, user } if *o == owner && *user == uid(8)),
    );
    assert_eq!(rechecks.count(), 2, "one per confirmed key");
    assert_eq!(h.forget_peer_key(sid, uid(8), &new).await, KeyChange::Kept);
    assert_eq!(h.forget_peer_key(sid, uid(8), &old).await, KeyChange::Done);
    let checked_again = |d: &VoiceDirective| matches!(d, VoiceDirective::PinsChanged { .. });
    let rechecks = engine.directives().into_iter().filter(checked_again);
    assert_eq!(rechecks.count(), 3, "and one for the forgotten key");
    let kept = h.trusted_keys(sid, uid(8)).unwrap();
    assert_eq!(kept.len(), 1);
    assert!(kept[0].confirmed && *kept[0].key == *new);

    h.voice().on_signal(
        sid,
        VoiceSignal::Left {
            channel: ch(10),
            user: uid(8),
        },
    );
    assert_eq!(peer_now(), None);
    // Edge case: what the engine still had to say about them comes behind
    // the leave; its own word that they left clears it.
    for (kind, known) in [
        (peer(PeerTrust::Verified, &new), Some(PeerTrust::Verified)),
        (VoiceOutputKind::PeerGone(uid(8)), None),
    ] {
        engine.emit(VoiceOutput { owner, kind }).await.unwrap();
        until("taken over", || peer_now() == known).await;
    }
    let CallStatus::Held { media, .. } = h.call_status().borrow().clone() else {
        panic!("held")
    };
    assert!(media.own_safety.is_some());
    let changed = VoiceNotice::PeerKeyChanged {
        session: sid,
        user: uid(8),
    };
    assert_eq!(notices(&h), [changed]);
    h.shutdown().await;
}

/// A key that could not be written still counts for this run, and the user
/// hears that it was not saved.
#[tokio::test]
async fn a_confirmed_key_that_cannot_be_written_is_reported() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    let (writer, task) = owncord_persist::PersistWriter::spawn();
    let path = std::env::temp_dir().join(format!("oc-trust-{}.json", std::process::id()));
    let store = PeerPinStore::open(path, writer.clone());
    writer.stop().await.unwrap();
    task.await.unwrap();
    h.set_peer_pins(store.clone());
    let security = CallSecurity {
        pins: store.book("a.example"),
        ..test_security(uid(7))
    };
    h.set_voice_security(sid, security).unwrap();
    let key = owncord_crypto::IdentityKey::generate().unwrap();
    let key = key.public().to_base64();
    assert_eq!(
        h.confirm_peer_key(sid, uid(8), &key).await,
        KeyChange::NotSaved
    );
    assert_eq!(h.trusted_keys(sid, uid(8)).map(|k| k.len()), Some(1));
    h.shutdown().await;
}
