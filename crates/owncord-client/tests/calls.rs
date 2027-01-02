//! Starting and answering DM calls through the client: the ring waits for
//! the media, and a call the server will not ring for is left again.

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

use common::{ch, connected, params, until};
use std::sync::Arc;
use std::time::Duration;

use owncord_client::{
    CallStatus, Client, ClientHandle, ClientTimings, ConnectParams, DmCallOutcome,
};
use owncord_core::DeltaView;
use owncord_proto::{PROTOCOL_EPOCH, SessionId, UserId, WsErrorCode};
use owncord_testserver::{FakeServer, VirtualDevice};
use owncord_voice_api::{
    EngineState, FakeVoiceEngine, VoiceDirective, VoiceOutput, VoiceOutputKind, output_channel,
    test_security,
};
use serde_json::json;
use tokio::task::JoinHandle;
use tokio::time::Instant;

const TOKEN: &str = "device-a";
const ME: i64 = 7;
const ALICE: i64 = 2;

struct Harness {
    _client: Client,
    server: FakeServer,
    engine: Arc<FakeVoiceEngine>,
    handle: ClientHandle,
    session: SessionId,
    dm: i64,
    alice: VirtualDevice,
}

impl Harness {
    async fn connected() -> Self {
        let server = FakeServer::new();
        server.add_account(TOKEN, ME, "me");
        server.add_account("alice", ALICE, "alice");
        let alice = server.virtual_device("alice");
        alice.send("auth", json!({"token": "alice", "epoch": PROTOCOL_EPOCH}));
        let dm = server.add_dm(ALICE, 0);
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine.clone(), rx, ClientTimings::default(), || {}).unwrap();
        let handle = client.handle();
        let session = handle
            .connect(ConnectParams {
                profile: "fake/a".into(),
                ..params(&server, TOKEN)
            })
            .await
            .unwrap();
        connected(&handle, session).await;
        handle
            .set_voice_security(session, test_security(UserId::new(ME).unwrap()))
            .unwrap();
        Self {
            _client: client,
            server,
            engine,
            handle,
            session,
            dm,
            alice,
        }
    }

    fn call(&self) -> JoinHandle<DmCallOutcome> {
        let (h, sid, dm) = (self.handle.clone(), self.session, ch(self.dm));
        tokio::spawn(async move { h.start_dm_call(sid, dm).await.unwrap() })
    }

    async fn held(&self) {
        let status = self.handle.call_status();
        until("held", || {
            matches!(&*status.borrow(), CallStatus::Held { .. })
        })
        .await;
    }

    async fn media_connects(&self) {
        self.media(true).await;
    }

    async fn media(&self, secured: bool) {
        let CallStatus::Held { owner, .. } = self.handle.call_status().borrow().clone() else {
            panic!("held")
        };
        self.engine
            .emit(VoiceOutput {
                owner,
                kind: VoiceOutputKind::State(EngineState::Connected { secured }),
            })
            .await
            .unwrap();
    }

    /// Every camera directive so far.
    fn cameras(&self) -> Vec<bool> {
        let camera = |d| match d {
            VoiceDirective::SetCamera { on, .. } => Some(on),
            _ => None,
        };
        (self.engine.directives().into_iter())
            .filter_map(camera)
            .collect()
    }

    fn rings(&self) -> usize {
        self.server.client_frames("call_ring").len()
    }
}

#[tokio::test(start_paused = true)]
async fn the_ring_waits_for_the_media_and_a_second_click_rings_once() {
    let h = Harness::connected().await;
    let first = h.call();
    // A double click: the server has not answered the join yet.
    assert_eq!(h.call().await.unwrap(), DmCallOutcome::AlreadyCalling);
    h.held().await;
    assert_eq!(h.call().await.unwrap(), DmCallOutcome::AlreadyCalling);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(h.rings(), 0, "still connecting");
    h.media(false).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(h.rings(), 0, "still securing");
    h.media_connects().await;
    assert_eq!(first.await.unwrap(), DmCallOutcome::Rang);
    assert_eq!(h.rings(), 1);
    // In the call already: calling again only rings.
    assert_eq!(h.call().await.unwrap(), DmCallOutcome::Rang);
    assert_eq!(h.rings(), 2);
    assert_eq!(h.server.client_frames("voice_join").len(), 1);
    h.handle.shutdown().await;
}

/// Edge case: the user hangs up while the media still connects, or the
/// join is refused.
#[tokio::test(start_paused = true)]
async fn a_call_left_or_refused_before_its_media_never_rings() {
    let h = Harness::connected().await;
    let call = h.call();
    h.held().await;
    h.handle.leave_voice(h.session);
    assert_eq!(call.await.unwrap(), DmCallOutcome::NotJoined);

    let dm = h.dm;
    h.server
        .script(|s| s.refuse_joins = vec![(dm, "FORBIDDEN")]);
    assert_eq!(h.call().await.unwrap(), DmCallOutcome::NotJoined);

    // Refused while another call is held: that one goes on.
    h.handle.join_voice(h.session, ch(10)).unwrap();
    h.held().await;
    assert_eq!(h.call().await.unwrap(), DmCallOutcome::NotJoined);
    assert_eq!(h.server.call_of_token(TOKEN), Some(10));
    assert_eq!(h.rings(), 0);
    h.handle.shutdown().await;
}

/// The connection drops for longer than the server keeps the call, before
/// its media is up: the call comes back, and the one who called learns that
/// it never rang.
#[tokio::test(start_paused = true)]
async fn a_call_lost_before_its_media_comes_back_without_a_ring() {
    let h = Harness::connected().await;
    let call = h.call();
    h.held().await;
    h.server.script(|s| s.force_full = true);
    h.server.cut_token(TOKEN);
    assert_eq!(call.await.unwrap(), DmCallOutcome::NotJoined);
    let there = |s: &CallStatus| match s {
        CallStatus::Idle => None,
        CallStatus::Joining { channel, .. } => Some(*channel),
        CallStatus::Held { owner, .. } => Some(owner.channel),
    };
    let status = h.handle.call_status();
    assert_eq!(there(&status.borrow()), Some(ch(h.dm)), "still in it");
    until("back", || h.server.client_frames("voice_join").len() == 2).await;
    h.held().await;
    assert_eq!(there(&status.borrow()), Some(ch(h.dm)));
    h.media_connects().await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(h.rings(), 0);
    let again = h.handle.ring_dm_call(h.session, ch(h.dm)).await;
    assert_eq!(again.unwrap(), DmCallOutcome::Rang);
    h.handle.shutdown().await;
}

/// Out of a call that goes on, a DM call is refused, or the user joins
/// another channel before it is answered: it can be started again at once.
#[tokio::test(start_paused = true)]
async fn a_refused_or_replaced_call_can_be_started_again_at_once() {
    for replaced in [false, true] {
        let h = Harness::connected().await;
        h.handle.join_voice(h.session, ch(10)).unwrap();
        h.held().await;
        let joins = || h.server.client_frames_of(TOKEN, "voice_join").len();
        if replaced {
            h.server.script(|s| s.swallow_joins = true);
        } else {
            let refused = vec![(h.dm, "RATE_LIMITED")];
            h.server.script(|s| s.refuse_joins = refused);
        }
        let from = Instant::now();
        let call = h.call();
        until("asked", || joins() == 2).await;
        if replaced {
            h.handle.join_voice(h.session, ch(11)).unwrap();
        }
        assert_eq!(call.await.unwrap(), DmCallOutcome::NotJoined);
        let _again = h.call();
        until("asked again", || joins() == 3 + usize::from(replaced)).await;
        assert!(from.elapsed() < Duration::from_secs(1));
        h.handle.shutdown().await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_ring_that_needs_acceptance_leaves_the_call_only_when_alone() {
    let h = Harness::connected().await;
    let dm = h.dm;
    h.server
        .script(|s| s.refuse_rings = vec![(dm, "CALL_REQUIRES_ACCEPTANCE")]);
    let refused = |left| DmCallOutcome::Refused {
        code: Some(WsErrorCode::CallRequiresAcceptance),
        left,
    };
    let call = h.call();
    h.held().await;
    h.media_connects().await;
    assert_eq!(call.await.unwrap(), refused(true));
    until("left", || h.server.call_of_token(TOKEN).is_none()).await;

    tokio::time::sleep(Duration::from_secs(5)).await;
    h.alice.send("voice_join", json!({"channel_id": dm}));
    let call = h.call();
    h.held().await;
    h.media_connects().await;
    assert_eq!(call.await.unwrap(), refused(false));
    assert_eq!(h.server.call_of_token(TOKEN), Some(dm));
    h.handle.shutdown().await;
}

/// Edge case: "Ring again" in a call the user is alone in, refused.
#[tokio::test(start_paused = true)]
async fn ringing_again_that_needs_acceptance_leaves_the_empty_call() {
    let h = Harness::connected().await;
    let dm = ch(h.dm);
    let ring = || h.handle.ring_dm_call(h.session, dm);
    assert_eq!(ring().await.unwrap(), DmCallOutcome::NotRung);
    let call = h.call();
    h.held().await;
    h.media_connects().await;
    assert_eq!(call.await.unwrap(), DmCallOutcome::Rang);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(ring().await.unwrap(), DmCallOutcome::Rang);
    assert_eq!(h.rings(), 2);
    tokio::time::sleep(Duration::from_secs(5)).await;
    h.server
        .script(|s| s.refuse_rings = vec![(h.dm, "CALL_REQUIRES_ACCEPTANCE")]);
    let refused = DmCallOutcome::Refused {
        code: Some(WsErrorCode::CallRequiresAcceptance),
        left: true,
    };
    assert_eq!(ring().await.unwrap(), refused);
    until("left", || h.server.call_of_token(TOKEN).is_none()).await;
    h.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn answering_joins_the_call_and_stops_the_ring() {
    let mut h = Harness::connected().await;
    h.alice.send("voice_join", json!({"channel_id": h.dm}));
    h.alice.send("call_ring", json!({"channel_id": h.dm}));
    let deltas = h.handle.deltas();
    let mut view = DeltaView::default();
    let mut ringing = || {
        view.apply_all(deltas.take_all().iter());
        view.calls.incoming.is_some()
    };
    until("ringing", &mut ringing).await;
    h.handle.answer_dm_call(h.session, ch(h.dm)).unwrap();
    until("the ring stopped", || !ringing()).await;
    h.held().await;
    assert_eq!(h.server.call_of_token(TOKEN), Some(h.dm));
    assert!(
        !h.alice
            .received()
            .iter()
            .any(|f| f["type"] == "call_declined")
    );
    h.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn answering_with_video_turns_the_camera_on_in_that_call_only() {
    let h = Harness::connected().await;
    let (sid, dm) = (h.session, ch(h.dm));
    h.alice.send("voice_join", json!({"channel_id": h.dm}));
    h.handle.answer_dm_video_call(sid, dm).unwrap();
    assert_eq!(h.cameras(), Vec::<bool>::new(), "not in the call yet");
    h.held().await;
    until("the camera", || h.cameras() == [true]).await;
    h.handle.leave_voice(sid);
    let status = h.handle.call_status();
    until("left", || matches!(&*status.borrow(), CallStatus::Idle)).await;
    h.handle.answer_dm_call(sid, dm).unwrap();
    h.held().await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(h.cameras(), [true], "a call without video");
    // Already in it: the camera goes on at once.
    h.handle.answer_dm_video_call(sid, dm).unwrap();
    until("the camera again", || h.cameras() == [true, true]).await;
    h.handle.shutdown().await;
}

/// Edge case: another join takes the place of the one with video before the
/// server answers.
#[tokio::test(start_paused = true)]
async fn the_camera_does_not_go_along_to_another_call() {
    let h = Harness::connected().await;
    let other = h.server.add_dm(ALICE, 0);
    h.handle.answer_dm_video_call(h.session, ch(h.dm)).unwrap();
    h.handle.answer_dm_call(h.session, ch(other)).unwrap();
    h.held().await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(h.server.call_of_token(TOKEN), Some(other));
    assert_eq!(h.cameras(), Vec::<bool>::new());
    h.handle.shutdown().await;
}

/// Edge case: the camera is switched off in the call that still runs, while
/// the one with video is being joined.
#[tokio::test(start_paused = true)]
async fn a_camera_switched_off_in_a_call_stays_off_in_the_next() {
    let h = Harness::connected().await;
    let next = h.server.add_dm(ALICE, 0);
    h.handle.answer_dm_call(h.session, ch(h.dm)).unwrap();
    h.held().await;
    h.handle.answer_dm_video_call(h.session, ch(next)).unwrap();
    h.handle.set_voice_camera(false);
    until("the next call", || {
        h.server.call_of_token(TOKEN) == Some(next)
    })
    .await;
    h.held().await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(!h.cameras().contains(&true), "{:?}", h.cameras());
    h.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn a_video_call_starts_with_the_camera_and_rings() {
    let h = Harness::connected().await;
    let (handle, sid, dm) = (h.handle.clone(), h.session, ch(h.dm));
    let call = tokio::spawn(async move { handle.start_dm_video_call(sid, dm).await.unwrap() });
    h.held().await;
    until("the camera", || h.cameras() == [true]).await;
    h.media_connects().await;
    assert_eq!(call.await.unwrap(), DmCallOutcome::Rang);
    assert_eq!(h.rings(), 1);
    h.handle.shutdown().await;
}

/// Edge case: the user thinks better of the camera while the call is still
/// being joined, by its button or with a plain answer.
#[tokio::test(start_paused = true)]
async fn the_camera_can_be_taken_back_before_the_call_is_there() {
    for by_button in [true, false] {
        let h = Harness::connected().await;
        let (sid, dm) = (h.session, ch(h.dm));
        h.handle.answer_dm_video_call(sid, dm).unwrap();
        let shown = |on| {
            matches!(&*h.handle.call_status().borrow(),
                CallStatus::Joining { resumes, .. } if resumes.camera == on)
        };
        assert!(shown(true), "it shows as on its way");
        if by_button {
            h.handle.set_voice_camera(false);
        } else {
            h.handle.answer_dm_call(sid, dm).unwrap();
        }
        assert!(shown(false));
        h.held().await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(h.cameras(), Vec::<bool>::new(), "{by_button}");
        // In the call a plain answer leaves a camera that is on alone.
        h.handle.answer_dm_video_call(sid, dm).unwrap();
        h.handle.answer_dm_call(sid, dm).unwrap();
        until("the camera", || h.cameras() == [true]).await;
        h.handle.shutdown().await;
    }
}
