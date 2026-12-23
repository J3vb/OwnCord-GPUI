//! Age-restricted channels in the session: nothing of one is asked for or
//! held until the viewer agreed, and a consent given or taken back on this
//! or another device opens or closes it.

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
use std::time::Duration;

use owncord_core::{
    ApiError, ConnectionState, DeltaView, ServerSession, SessionCommand, SessionConfig,
    SessionHandle, SessionParams, SharedAccumulator, VisiblePanes, WindowKey,
};
use owncord_proto::{ChannelId, SessionId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use secrecy::SecretString;
use serde_json::json;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const TOKEN: &str = "device-a";
const ME: i64 = 7;

fn w() -> WindowKey {
    WindowKey(ChannelId::new(1).unwrap())
}

struct Harness {
    session: Option<ServerSession>,
    handle: SessionHandle,
    acc: Arc<SharedAccumulator>,
    view: DeltaView,
    panes: watch::Sender<VisiblePanes>,
    _voice: mpsc::Receiver<owncord_core::VoiceSignal>,
}

impl Harness {
    fn new(server: &FakeServer) -> Self {
        let sid = SessionId::new(1).unwrap();
        let acc = Arc::new(SharedAccumulator::new(|| {}));
        let (voice_tx, voice) = mpsc::channel(16);
        let (panes, panes_rx) = watch::channel(VisiblePanes::default());
        let session = ServerSession::spawn(SessionParams {
            session_id: sid,
            token: SecretString::from(TOKEN),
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
            sink: acc.clone(),
            alerts: None,
            voice: voice_tx,
            panes: panes_rx,
            first_sign_in: false,
            leave_owed: false,
            rng_seed: Some(42),
            parent: CancellationToken::new(),
        });
        Self {
            handle: session.handle(),
            session: Some(session),
            acc,
            view: DeltaView::default(),
            panes,
            _voice: voice,
        }
    }

    fn ids(&mut self) -> Vec<i64> {
        let groups = self.acc.take_all();
        self.view.apply_all(groups.iter());
        self.view.server_ids(w())
    }

    async fn until(&mut self, what: &str, mut f: impl FnMut(&mut Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(120);
        while !f(self) {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn agreed(&mut self) -> bool {
        let groups = self.acc.take_all();
        self.view.apply_all(groups.iter());
        (self.view.channels.iter()).any(|c| c.id == w().0 && !c.needs_age_consent())
    }

    /// Connects, then shows channel 1, as the app does once it has the tree.
    async fn connected(&mut self) {
        self.until("connected", |h| {
            matches!(
                *h.handle.state().borrow(),
                ConnectionState::Connected { .. }
            )
        })
        .await;
        self.panes.send_replace(VisiblePanes {
            session_id: SessionId::new(1),
            main_channel: Some(w().0),
            window_focused: true,
            main_at_bottom: true,
            ..VisiblePanes::default()
        });
    }

    /// Lets everything the session started run out.
    async fn settle(&self) {
        tokio::time::sleep(Duration::from_secs(2)).await;
    }

    async fn finish(mut self) {
        let s = self.session.take().unwrap();
        let _ = s.finish(Duration::from_secs(2)).await;
    }
}

/// A server whose channel 1 is age-restricted, with `posts` messages.
fn restricted(posts: usize) -> FakeServer {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    for i in 0..posts {
        server.post(1, 2, &format!("m{i}"));
    }
    server.patch_channel(1, &json!({"nsfw": true, "nsfw_acknowledged": false}));
    server
}

fn focused(server: &FakeServer) -> bool {
    let frames = server.client_frames("channel_focus");
    frames.iter().any(|f| f["payload"]["channel_id"] == 1)
}

#[tokio::test(start_paused = true)]
async fn nothing_of_the_channel_is_asked_for_before_consent() {
    let server = restricted(3);
    let mut h = Harness::new(&server);
    h.connected().await;
    h.settle().await;
    assert!(!focused(&server));
    assert_eq!(server.refused_reads(), Vec::<i64>::new());
    assert_eq!(h.ids(), Vec::<i64>::new());

    let answer = h.handle.set_age_consent(w().0, true).unwrap();
    answer.await.unwrap().unwrap();
    assert!(h.agreed());
    let all = server.message_ids(1);
    h.until("the messages", |h| h.ids() == all).await;
    assert!(focused(&server));
    assert_eq!(server.refused_reads(), Vec::<i64>::new());

    // Taking it back drops what was read.
    let answer = h.handle.set_age_consent(w().0, false).unwrap();
    answer.await.unwrap().unwrap();
    h.until("no messages", |h| h.ids().is_empty()).await;
    assert!(!h.agreed());
    assert_eq!(server.consents(), [(1, true), (1, false)]);
    h.finish().await;
}

/// Another device withdraws while this one's agreement is on its way: the
/// channel stays closed here.
#[tokio::test(start_paused = true)]
async fn a_withdrawal_elsewhere_beats_an_agreement_in_flight() {
    let server = restricted(3);
    let mut h = Harness::new(&server);
    h.connected().await;
    server.hold_consents(true);
    let answer = h.handle.set_age_consent(w().0, true).unwrap();
    h.until("the server took it", |_| !server.consents().is_empty())
        .await;
    server.consent_elsewhere(1, false);
    h.settle().await;
    server.hold_consents(false);
    let refused = answer.await.unwrap();
    assert!(matches!(refused, Err(ApiError::Unavailable)));
    h.settle().await;
    assert!(!h.agreed());
    assert_eq!(h.ids(), Vec::<i64>::new());
    assert_eq!(server.refused_reads(), Vec::<i64>::new());
    h.finish().await;
}

/// A withdrawal for another channel does not touch the agreement.
#[tokio::test(start_paused = true)]
async fn a_withdrawal_for_another_channel_changes_nothing_here() {
    let server = restricted(3);
    server.patch_channel(2, &json!({"nsfw": true, "nsfw_acknowledged": true}));
    let mut h = Harness::new(&server);
    h.connected().await;
    server.hold_consents(true);
    let answer = h.handle.set_age_consent(w().0, true).unwrap();
    h.until("the server took it", |_| !server.consents().is_empty())
        .await;
    server.consent_elsewhere(2, false);
    h.settle().await;
    server.hold_consents(false);
    answer.await.unwrap().unwrap();
    assert!(h.agreed());
    h.finish().await;
}

/// Consent goes away while another server is on screen: a reconnect asks
/// for the channel no more.
#[tokio::test(start_paused = true)]
async fn a_server_in_the_background_lets_go_of_a_closed_channel() {
    let server = restricted(3);
    server.patch_channel(1, &json!({"nsfw_acknowledged": true}));
    let mut h = Harness::new(&server);
    h.connected().await;
    h.until("the channel", |_| focused(&server)).await;
    h.panes.send_replace(VisiblePanes {
        session_id: SessionId::new(2),
        ..VisiblePanes::default()
    });
    h.settle().await;
    let focuses = || server.client_frames("channel_focus").len();
    let before = focuses();
    server.consent_elsewhere(1, false);
    h.settle().await;
    let signed_in = server.auth_count();
    server.cut_all();
    h.until("signed in again", |_| server.auth_count() > signed_in)
        .await;
    h.settle().await;
    assert_eq!(focuses(), before);
    h.finish().await;
}

/// The viewer withdraws on another device, or a moderator restricts the
/// channel, while its messages are on screen.
#[tokio::test(start_paused = true)]
async fn an_open_channel_closes_when_consent_goes_away() {
    let server = restricted(3);
    server.patch_channel(1, &json!({"nsfw_acknowledged": true}));
    let all = server.message_ids(1);
    let mut h = Harness::new(&server);
    h.connected().await;
    h.until("the messages", |h| h.ids() == all).await;

    server.consent_elsewhere(1, false);
    h.until("no messages", |h| h.ids().is_empty()).await;
    assert!(!h.agreed());

    // Agreed on the other device: it opens here too.
    server.consent_elsewhere(1, true);
    h.until("the messages again", |h| h.ids() == all).await;
    h.finish().await;
}

/// The session missed the withdrawal: the server's refusal closes it.
#[tokio::test(start_paused = true)]
async fn a_refused_read_closes_the_channel() {
    let server = restricted(3);
    server.patch_channel(1, &json!({"nsfw_acknowledged": true}));
    let all = server.message_ids(1);
    let mut h = Harness::new(&server);
    h.connected().await;
    h.until("the messages", |h| h.ids() == all).await;
    server.patch_channel(1, &json!({"nsfw_acknowledged": false}));
    let (reply, read) = tokio::sync::oneshot::channel();
    let ask = SessionCommand::LoadPins {
        channel: w().0,
        reply,
    };
    h.handle.command(ask).unwrap();
    assert!(read.await.unwrap().is_err());
    h.until("no messages", |h| h.ids().is_empty()).await;
    assert!(!h.agreed());
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_channel_without_the_restriction_refuses_consent() {
    let server = restricted(1);
    server.patch_channel(1, &json!({"nsfw": false}));
    let mut h = Harness::new(&server);
    h.connected().await;
    let answer = h.handle.set_age_consent(w().0, true).unwrap();
    assert_eq!(answer.await.unwrap().unwrap_err().status(), Some(409));
    assert_eq!(server.consents(), Vec::<(i64, bool)>::new());
    h.finish().await;
}
