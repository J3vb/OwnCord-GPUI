//! What the suites about a call share: a client over the fake engine and the
//! fake server in memory, signed in and in a call, under paused tokio time
//! (G-120).

#![allow(dead_code, reason = "each suite is its own binary and uses a part")]

use std::sync::Arc;
use std::time::Duration;

use owncord_client::{Client, ClientHandle, ClientTimings, ConnectParams};
use owncord_core::{ConnectionState, SessionConfig};
use owncord_proto::{ChannelId, SessionId, UserId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_voice_api::{
    CallOwnership, FakeVoiceEngine, VoiceOutput, VoiceOutputKind, VoiceOwner, output_channel,
    test_security,
};
use secrecy::SecretString;
use tokio::time::Instant;

/// The token of this device.
pub const A: &str = "device-a";

pub fn server() -> FakeServer {
    let s = FakeServer::new();
    s.add_account(A, 7, "me");
    s
}

pub fn start() -> (Client, Arc<FakeVoiceEngine>) {
    let (tx, rx) = output_channel();
    let engine = Arc::new(FakeVoiceEngine::new(tx));
    let client = Client::start(engine.clone(), rx, ClientTimings::default(), || {}).unwrap();
    (client, engine)
}

pub fn params(server: &FakeServer) -> ConnectParams {
    ConnectParams {
        profile: format!("fake/{A}"),
        token: SecretString::from(A),
        connector: Arc::new(MemConnector::new(server.clone())),
        history: server.history(),
        dms: server.dms(),
        assets: server.assets(),
        warm: None,
        search: server.search(),
        uploads: server.uploads(),
        profile_source: server.profile(),
        privacy_source: server.privacy(),
        channels_source: server.channel_routes(),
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

pub async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

pub async fn settle() {
    tokio::time::sleep(Duration::from_millis(100)).await;
}

/// Signed in and able to join a call.
pub async fn sign_in(params: ConnectParams, h: &ClientHandle) -> SessionId {
    let sid = h.connect(params).await.unwrap();
    let state = h.connection_state(sid).unwrap();
    until("connected", || {
        matches!(*state.borrow(), ConnectionState::Connected { .. })
    })
    .await;
    h.set_voice_security(sid, test_security(UserId::new(7).unwrap()))
        .unwrap();
    sid
}

/// A call held in channel 10.
pub async fn held(server: &FakeServer, h: &ClientHandle) -> (SessionId, VoiceOwner) {
    held_with(params(server), h).await
}

pub async fn held_with(params: ConnectParams, h: &ClientHandle) -> (SessionId, VoiceOwner) {
    let sid = sign_in(params, h).await;
    h.join_voice(sid, ChannelId::new(10).unwrap()).unwrap();
    until("held", || owner(h, sid).is_some()).await;
    (sid, owner(h, sid).unwrap())
}

pub fn owner(h: &ClientHandle, sid: SessionId) -> Option<VoiceOwner> {
    match h.ownership(sid) {
        CallOwnership::HeldHere(owner) => Some(owner),
        _ => None,
    }
}

pub async fn emit(engine: &FakeVoiceEngine, owner: VoiceOwner, kind: VoiceOutputKind) {
    engine.emit(VoiceOutput { owner, kind }).await.unwrap();
    settle().await;
}
