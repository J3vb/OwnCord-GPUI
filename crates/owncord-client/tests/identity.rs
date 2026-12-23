//! The voice identity key and a slow keychain (D-59): the session signs in
//! without the key rather than wait, and the call security is still set
//! once the key lands.
//!
//! A binary of its own, on the normal clock: the identity load is one at a
//! time per process (a static lock), and a load held for real time here
//! would let the paused-time tests of `tests/client.rs` run past their
//! deadlines meanwhile (G-369).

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
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_client::{
    AccountData, Client, ClientHandle, ClientTimings, ConnectParams, PeerPinStore, SignOutApi,
    load_identity,
};
use owncord_core::{ConnectionState, SessionConfig};
use owncord_platform::{Keychain, KeyringBackend, PlatformError, SecretBackend};
use owncord_proto::{ChannelId, SessionId, UserId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_transport::TransportError;
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;
use tokio::time::Instant;

const A: &str = "device-a";
const HOST: &str = "chat.example";

struct NoLogout;

impl SignOutApi for NoLogout {
    fn logout(
        &self,
        _token: SecretString,
    ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + '_>> {
        Box::pin(async { Ok(()) })
    }
}

fn params(server: &FakeServer, keychain: &Keychain) -> ConnectParams {
    ConnectParams {
        profile: format!("fake/{A}"),
        token: SecretString::from(A),
        connector: Arc::new(MemConnector::new(server.clone())),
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
        account: Some(AccountData {
            api: Arc::new(NoLogout),
            keychain: keychain.clone(),
            user: UserId::new(7).unwrap(),
            host: HOST.to_owned(),
            dirs: Vec::new(),
            blobs: None,
            warm: None,
        }),
        server: None,
        media: None,
    }
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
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

/// With a pin store set, a session with an account sends this device's
/// identity key in `auth` (E2E-3), and its call security is set by the
/// time the session is connected.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_identity_key_rides_in_auth() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (tx, rx) = output_channel();
    // Far above any hold of the one-at-a-time identity lock by the other
    // test of this binary (two 300 ms keychain calls).
    let timings = ClientTimings {
        identity: Duration::from_secs(30),
        ..ClientTimings::default()
    };
    let client = Client::start(Arc::new(FakeVoiceEngine::new(tx)), rx, timings, || {}).unwrap();
    let h = client.handle();
    h.set_peer_pins(PeerPinStore::in_memory());
    let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
    let sid = h.connect(params(&server, &keychain)).await.unwrap();
    connected(&h, sid).await;
    let key = load_identity(&keychain, UserId::new(7).unwrap(), HOST)
        .await
        .unwrap()
        .public;
    let auth = server.client_frames_of(A, "auth");
    assert_eq!(auth[0]["payload"]["identity_public_key"], key.as_str());
    h.join_voice(sid, ChannelId::new(10).unwrap()).unwrap();
    h.shutdown().await;
}

/// A keychain slower than `ClientTimings::identity`: the session signs in
/// without the key rather than wait, and the call security is still set
/// once the key lands.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_identity_key_does_not_hold_the_sign_in() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let timings = ClientTimings {
        identity: Duration::from_millis(20),
        ..ClientTimings::default()
    };
    let (tx, rx) = output_channel();
    let client = Client::start(Arc::new(FakeVoiceEngine::new(tx)), rx, timings, || {}).unwrap();
    let h = client.handle();
    h.set_peer_pins(PeerPinStore::in_memory());
    let keychain = Keychain::new(Arc::new(SlowKeychain::default()));
    let sid = h.connect(params(&server, &keychain)).await.unwrap();
    connected(&h, sid).await;
    let auth = server.client_frames_of(A, "auth");
    assert!(auth[0]["payload"].get("identity_public_key").is_none());
    until("security set", || {
        h.join_voice(sid, ChannelId::new(10).unwrap()).is_ok()
    })
    .await;
    h.shutdown().await;
}

/// An in-memory keychain whose every call takes 300 ms.
#[derive(Default)]
struct SlowKeychain(Mutex<std::collections::HashMap<String, String>>);

impl SlowKeychain {
    fn wait() {
        // Runs on the blocking pool: block for the delay.
        let (_tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
        let _ = rx.recv_timeout(Duration::from_millis(300));
    }
}

impl SecretBackend for SlowKeychain {
    fn get(&self, account: &str) -> Result<Option<SecretString>, PlatformError> {
        Self::wait();
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(account)
            .map(|v| SecretString::from(v.as_str())))
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), PlatformError> {
        Self::wait();
        self.0
            .lock()
            .unwrap()
            .insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), PlatformError> {
        Self::wait();
        self.0.lock().unwrap().remove(account);
        Ok(())
    }
}
