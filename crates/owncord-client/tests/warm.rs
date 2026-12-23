//! Warm start through the client (D-194): a server switch keeps the
//! account's snapshot with the session's last state, and sign-out removes
//! it for good, even when a save comes late.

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
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use owncord_client::{
    AccountData, AppPaths, Client, ClientHandle, ClientTimings, ConnectParams, SignOutApi,
    TeardownKind, WarmFile,
};
use owncord_core::{ConnectionState, SessionConfig, Warm, WarmSink};
use owncord_platform::{Keychain, KeyringBackend};
use owncord_proto::{SessionId, UserId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_transport::TransportError;
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;
use tokio::time::Instant;

const TOKEN: &str = "device-a";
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

/// A scratch folder under the OS temp directory, removed on drop
/// (`tempfile` is owncord-persist's alone, check-deps).
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(name: &str) -> Scratch {
    let dir = std::env::temp_dir().join(format!("oc-warm-client-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Scratch(dir)
}

async fn connect(
    h: &ClientHandle,
    server: &FakeServer,
    file: &WarmFile,
    dirs: &[PathBuf],
) -> SessionId {
    let params = ConnectParams {
        profile: format!("fake/{TOKEN}"),
        token: SecretString::from(TOKEN),
        connector: Arc::new(MemConnector::new(server.clone())),
        history: server.history(),
        dms: server.dms(),
        assets: server.assets(),
        warm: Some(Warm {
            seed: file.load(),
            sink: Arc::new(file.clone()),
        }),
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
            keychain: Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap())),
            user: UserId::new(7).unwrap(),
            host: HOST.to_owned(),
            dirs: dirs.to_vec(),
            blobs: None,
            warm: Some(file.clone()),
        }),
        server: None,
        media: None,
    };
    let sid = h.connect(params).await.unwrap();
    let st = h.connection_state(sid).unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    while !matches!(*st.borrow(), ConnectionState::Connected { .. }) {
        assert!(Instant::now() < end, "timed out connecting");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    sid
}

#[tokio::test]
async fn a_switch_keeps_the_snapshot_and_sign_out_removes_it_for_good() {
    let tmp = scratch("teardown");
    let server = FakeServer::new();
    server.add_account(TOKEN, 7, "me");
    let paths = AppPaths::from_root(&tmp.0);
    let (file, dirs) = WarmFile::for_account(&paths, HOST, UserId::new(7).unwrap()).unwrap();
    let (tx, rx) = output_channel();
    let client = Client::start(
        Arc::new(FakeVoiceEngine::new(tx)),
        rx,
        ClientTimings::default(),
        || {},
    )
    .unwrap();
    let h = client.handle();

    // The session's end saves its state; the next session starts from it.
    let sid = connect(&h, &server, &file, &dirs).await;
    let report = h.teardown(sid, TeardownKind::SwitchServer).await;
    assert!(!report.cleanup_failed, "{report:?}");
    h.ack_session_ended(sid);
    let end = Instant::now() + Duration::from_secs(10);
    let saved = loop {
        if let Some(w) = file.load() {
            break w;
        }
        assert!(Instant::now() < end, "no snapshot after the session ended");
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    let ids: Vec<i64> = saved.channels.iter().map(|c| c.id.get()).collect();
    assert_eq!(ids, [1, 2, 10]);

    // Sign-out: the folders go, and a save that arrives late does not bring
    // the snapshot back.
    let sid = connect(&h, &server, &file, &dirs).await;
    let report = h.teardown(sid, TeardownKind::SignOut).await;
    assert!(!report.cleanup_failed, "{report:?}");
    h.ack_session_ended(sid);
    assert!(dirs.iter().all(|d| !d.exists()));
    file.save(saved.clone()).await;
    assert!(!dirs[0].exists());
    assert_eq!(file.load(), None);
    h.shutdown().await;
}
