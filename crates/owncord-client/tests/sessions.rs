//! Sessions of a client: one per profile, shutdown within one budget,
//! sign-out and forget, when the token is saved, the alert queue and the
//! server map.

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

mod common;

use common::{
    A, B, FakeLogout, HOST, account, ack_ended, ch, connected, entry, params, params_with, server,
    start, uid, until,
};
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_client::downloads::{Progress, SaveError};
use owncord_client::{
    AccountData, Client, ClientError, ClientHandle, ClientTimings, ConnectParams, SignOutApi,
    TeardownKind, connect_then_remember,
};
use owncord_core::VoiceSignal;
use owncord_platform::{AccountKind, Keychain, KeyringBackend, PlatformError, SecretBackend};
use owncord_proto::payloads::VoiceStateRow;
use owncord_proto::{SessionId, UserId};
use owncord_testserver::MemConnector;
use owncord_transport::{
    AddrPolicy, PinStore, ServerAddr, Transport, TransportError, TransportOptions,
};
use owncord_voice_api::{FakeVoiceEngine, output_channel, test_security};
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use tokio::time::Instant;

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

/// What each way to a file of `session` answers: a picture, a clip, a part of
/// a video, the start of a text and a download.
async fn file_errors(h: &ClientHandle, session: SessionId) -> [SaveError; 5] {
    let path = || String::from("/api/v1/files/a");
    let dest = PathBuf::from("never-written");
    let (picture, clip) = (h.media_fetch(), h.clip_fetch());
    let (video, text, file) = (h.video_fetch(), h.text_fetch(), h.file_saver());
    [
        picture.fetch(session, path(), 9).await.unwrap_err().into(),
        (clip.fetch_clip(session, "a".into(), 9).await)
            .unwrap_err()
            .into(),
        (video.fetch_part(session, "a".into(), 0..9, 9).await)
            .unwrap_err()
            .into(),
        text.head(session, path(), 9).await.unwrap_err().into(),
        (file
            .save(session, "a".into(), dest, Arc::new(Progress::default()))
            .await)
            .unwrap_err(),
    ]
}

/// Files come through a live session only: one that ended asks its server
/// for nothing more, whatever kind of file it is.
#[tokio::test]
async fn no_file_is_asked_for_after_the_session_ended() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    // A server that does not answer: a fetch that goes out fails otherwise
    // than one that is not made.
    let policy = AddrPolicy {
        allow_plain_loopback: true,
    };
    let nobody = ServerAddr::parse("http://127.0.0.1:1", policy).unwrap();
    let pins = Arc::new(PinStore::new(None));
    let transport = Transport::new(nobody, pins, TransportOptions::default()).unwrap();
    let media = Some(Arc::new(transport));
    let params = ConnectParams {
        media,
        ..params(&server, A)
    };
    let sid = h.connect(params).await.unwrap();
    connected(&h, sid).await;
    for e in file_errors(&h, sid).await {
        assert!(matches!(e, SaveError::Network(None)), "asked: {e:?}");
    }
    h.teardown(sid, TeardownKind::SwitchServer).await;
    for e in file_errors(&h, sid).await {
        assert!(matches!(e, SaveError::NoSession), "not asked: {e:?}");
    }
    h.shutdown().await;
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

fn server_addr() -> owncord_transport::ServerAddr {
    owncord_transport::ServerAddr::parse(
        "https://chat.example.org:8443",
        owncord_transport::AddrPolicy::default(),
    )
    .unwrap()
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
