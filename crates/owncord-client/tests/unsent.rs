//! A message the server never answered is kept across a restart, waits for
//! the user and goes out under its first id (section 4.6).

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

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use owncord_client::{
    AccountData, Client, ClientHandle, ClientTimings, ConnectParams, SignOutApi, TeardownKind,
    WarmFile,
};
use owncord_core::{
    ConnectionState, DeltaView, FailReason, MessageKey, RowState, SessionConfig, VisiblePanes,
    WindowKey,
};
use owncord_persist::AppPaths;
use owncord_platform::{Keychain, KeyringBackend};
use owncord_proto::{ChannelId, ClientMessageId, SessionId, UserId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_transport::TransportError;
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;
use tokio::time::Instant;

const TOKEN: &str = "device-a";
const HOST: &str = "chat.example.org";
const ME: i64 = 7;

struct NoLogout;

impl SignOutApi for NoLogout {
    fn logout(
        &self,
        _: SecretString,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + '_>> {
        Box::pin(async { Ok(()) })
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

/// One run of the app.
struct Run {
    client: Client,
    h: ClientHandle,
    sid: SessionId,
    view: DeltaView,
}

impl Run {
    async fn start(server: &FakeServer, root: &Scratch, keychain: &Keychain) -> Self {
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
        let h = client.handle();
        let user = UserId::new(ME).unwrap();
        let (warm, dirs) =
            WarmFile::for_account(&AppPaths::from_root(&root.0), HOST, user).unwrap();
        let sid = h
            .connect(ConnectParams {
                profile: "fake/me".into(),
                token: SecretString::from(TOKEN),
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
                    user,
                    host: HOST.into(),
                    dirs,
                    blobs: None,
                    warm: Some(warm),
                }),
                server: None,
                media: None,
            })
            .await
            .unwrap();
        h.navigate(VisiblePanes {
            session_id: Some(sid),
            main_channel: Some(ch(1)),
            window_focused: true,
            main_at_bottom: true,
            ..VisiblePanes::default()
        });
        let mut run = Self {
            client,
            h,
            sid,
            view: DeltaView::default(),
        };
        let state = run.h.connection_state(sid).unwrap();
        run.until("connected", |_| {
            matches!(*state.borrow(), ConnectionState::Connected { .. })
        })
        .await;
        run
    }

    async fn until(&mut self, what: &str, f: impl Fn(&DeltaView) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            let groups = self.h.deltas().take_all();
            self.view.apply_all(groups.iter());
            if f(&self.view) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

fn states(view: &DeltaView) -> Vec<(MessageKey, RowState)> {
    view.windows
        .get(&WindowKey(ch(1)))
        .into_iter()
        .flatten()
        .map(|r| (r.key, r.state))
        .collect()
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_message_waits_across_a_restart_and_goes_out_once() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    let root = Scratch(std::env::temp_dir().join(format!("oc-unsent-run-{}", std::process::id())));
    let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));

    // The connection swallows the message: no answer ever comes.
    server.script(|s| s.swallow_sends = true);
    let run = Run::start(&server, &root, &keychain).await;
    let ticket = run
        .h
        .send_message(run.sid, ch(1), "see you at eight".into())
        .unwrap();
    let id: ClientMessageId = ticket.result.await.unwrap().unwrap();
    run.h.shutdown().await;
    drop(run.client);

    server.script(|s| s.swallow_sends = false);
    let before = server.client_frames("chat_send").len();
    let mut run = Run::start(&server, &root, &keychain).await;
    let left = vec![(
        MessageKey::Local(id),
        RowState::Failed(FailReason::Recovered),
    )];
    run.until("the kept message", |v| states(v) == left).await;
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(
        server.client_frames("chat_send").len(),
        before,
        "never sent by itself"
    );

    run.h.retry_message(run.sid, id).unwrap();
    run.until("sent", |v| {
        matches!(
            states(v).as_slice(),
            [(MessageKey::Server(_), RowState::Delivered)]
        )
    })
    .await;
    assert_eq!(server.message_ids(1).len(), 1);
    run.h.teardown(run.sid, TeardownKind::SwitchServer).await;
    run.h.ack_session_ended(run.sid);
    drop(run.client);

    let mut run = Run::start(&server, &root, &keychain).await;
    run.until("history", |v| states(v).len() == 1).await;
    assert!(
        matches!(states(&run.view)[0].0, MessageKey::Server(_)),
        "nothing is left to send"
    );
    run.h.shutdown().await;
}
