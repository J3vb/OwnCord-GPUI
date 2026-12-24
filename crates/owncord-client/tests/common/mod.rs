//! The one harness the client suites share: the scripted fake server, a
//! client over the fake voice engine, the parameters of a sign-in in memory,
//! the waits for what the client does, and what the call suites read of the
//! engine and of the user's notices. A suite that needs another value
//! writes `ConnectParams { media, ..params(&server, A) }`.

#![allow(dead_code, reason = "each suite is its own binary and uses a part")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_client::{
    AccountData, Client, ClientHandle, ClientTimings, ConnectParams, SignOutApi, VoiceNotice,
};
use owncord_core::{ConnectionState, DeltaKind, SessionConfig};
use owncord_platform::{AccountKind, Keychain, KeychainAccount};
use owncord_proto::payloads::{CallEnd, VoiceStateRow};
use owncord_proto::{ChannelId, SessionId, UserId, WsErrorCode};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_transport::TransportError;
use owncord_voice_api::{
    CallOwnership, DisconnectReason, FakeVoiceEngine, OutboundSignal, VoiceDirective, VoiceOutput,
    VoiceOutputKind, VoiceOwner, output_channel, test_security,
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use tokio::time::Instant;

/// The tokens of two devices of one user.
pub const A: &str = "device-a";
pub const B: &str = "device-b";

pub fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

pub fn uid(id: i64) -> UserId {
    UserId::new(id).unwrap()
}

/// A fake server with the viewer's account on both devices.
pub fn server() -> FakeServer {
    let s = FakeServer::new();
    s.add_account(A, 7, "me");
    s.add_account(B, 7, "me");
    s
}

pub fn start(timings: ClientTimings) -> (Client, Arc<FakeVoiceEngine>) {
    let (tx, rx) = output_channel();
    let engine = Arc::new(FakeVoiceEngine::new(tx));
    let client = Client::start(engine.clone(), rx, timings, || {}).unwrap();
    (client, engine)
}

pub fn params(server: &FakeServer, token: &str) -> ConnectParams {
    params_with(server, token, MemConnector::new(server.clone()))
}

pub fn params_with(server: &FakeServer, token: &str, conn: MemConnector) -> ConnectParams {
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

/// Waits until `f` holds, for at most 120 s of the runtime's clock.
pub async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

pub async fn connected(h: &ClientHandle, sid: SessionId) {
    let st = h.connection_state(sid).unwrap();
    until("connected", || {
        matches!(*st.borrow(), ConnectionState::Connected { .. })
    })
    .await;
}

pub fn connects(engine: &FakeVoiceEngine) -> usize {
    engine
        .directives()
        .iter()
        .filter(|d| matches!(d, VoiceDirective::Connect { .. }))
        .count()
}

/// Signed in and able to join a call.
pub async fn sign_in(params: ConnectParams, h: &ClientHandle) -> SessionId {
    let sid = h.connect(params).await.unwrap();
    connected(h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    sid
}

/// Signs in on device A and joins channel 10, until the call is held.
pub async fn held(server: &FakeServer, h: &ClientHandle) -> SessionId {
    held_with(params(server, A), h).await.0
}

/// [`held`], with the owner of the call.
pub async fn held_call(server: &FakeServer, h: &ClientHandle) -> (SessionId, VoiceOwner) {
    held_with(params(server, A), h).await
}

/// [`held_call`], signed in with `params`.
pub async fn held_with(params: ConnectParams, h: &ClientHandle) -> (SessionId, VoiceOwner) {
    let sid = sign_in(params, h).await;
    h.join_voice(sid, ch(10)).unwrap();
    until("held", || owner(h, sid).is_some()).await;
    (sid, owner(h, sid).unwrap())
}

pub fn owner(h: &ClientHandle, sid: SessionId) -> Option<VoiceOwner> {
    match h.ownership(sid) {
        CallOwnership::HeldHere(owner) => Some(owner),
        _ => None,
    }
}

pub fn removed_by_server(engine: &FakeVoiceEngine) -> bool {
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

/// Time for what a call's report sets off to happen.
pub async fn settle() {
    tokio::time::sleep(Duration::from_millis(100)).await;
}

/// The engine reports `kind`, and what that sets off happens.
pub async fn emit(engine: &FakeVoiceEngine, owner: VoiceOwner, kind: VoiceOutputKind) {
    engine.emit(VoiceOutput { owner, kind }).await.unwrap();
    settle().await;
}

/// A command the session drops at once: trimming a window it has not got.
pub fn filler() -> owncord_core::SessionCommand {
    owncord_core::SessionCommand::ReleaseHistory {
        window: owncord_core::WindowKey(ch(999)),
    }
}

pub fn fill_commands(h: &ClientHandle, sid: SessionId) {
    // Nothing awaits after this, so the session task cannot drain the queue.
    let session = h.session(sid).unwrap();
    while session.command(filler()).is_ok() {}
}

pub struct FakeLogout(pub Mutex<Vec<String>>);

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

pub const HOST: &str = "chat.example";

pub fn entry(kind: AccountKind) -> KeychainAccount {
    KeychainAccount::new(kind, UserId::new(7).unwrap(), HOST).unwrap()
}

/// Acknowledges every `SessionEnded` the pump would apply, as the UI does.
pub fn ack_ended(h: &ClientHandle) -> Vec<SessionId> {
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

pub fn speak(owner: VoiceOwner) -> VoiceOutput {
    VoiceOutput {
        owner,
        kind: VoiceOutputKind::Frame(OutboundSignal::Speak(Some(true))),
    }
}

pub fn peer_state(user: i64) -> String {
    json!({"type": "voice_state", "payload": {
        "channel_id": 10, "user_id": user, "username": "b", "muted": false,
        "deafened": false, "camera": false, "screenshare": false,
        "server_muted": false, "server_deafened": false,
    }})
    .to_string()
}

pub fn account(keychain: &Keychain) -> AccountData {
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

/// The user's controls the engine got for `owner`'s call, in order.
pub fn controls_of(engine: &FakeVoiceEngine, owner: VoiceOwner) -> Vec<String> {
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

pub fn connect_owners(engine: &FakeVoiceEngine) -> Vec<VoiceOwner> {
    engine
        .directives()
        .into_iter()
        .filter_map(|d| match d {
            VoiceDirective::Connect { owner, .. } => Some(owner),
            _ => None,
        })
        .collect()
}

/// The notices waiting for the UI.
pub fn notices(h: &ClientHandle) -> Vec<VoiceNotice> {
    let mut rx = h.take_voice_notices().expect("taken once");
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

pub fn refused(session: SessionId, channel: i64, code: Option<WsErrorCode>) -> VoiceNotice {
    VoiceNotice::JoinRefused {
        session,
        channel: ch(channel),
        code,
    }
}

pub fn disconnected(session: SessionId, channel: i64, end: CallEnd) -> VoiceNotice {
    VoiceNotice::Disconnected {
        session,
        channel: ch(channel),
        end,
    }
}

/// The user's own row in channel 10.
pub fn own_row(deafened: bool, server_deafened: bool) -> VoiceStateRow {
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
