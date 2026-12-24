//! The screen this user shares, between the engine and the server: told to the
//! server once it is sent, taken off when the server refuses it, back when a
//! call lost with the connection is, and its sound with it. The session
//! reaches the fake server in memory under paused tokio time (G-120).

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

use owncord_client::{CallStatus, Client, ClientHandle, ClientTimings, ConnectParams, VoiceNotice};
use owncord_core::{ConnectionState, SessionConfig};
use owncord_proto::{ChannelId, SessionId, UserId, WsErrorCode};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_voice_api::{
    CallOwnership, CameraState, FakeVoiceEngine, ScreenShare, ScreenShareProblem, ScreenShareState,
    ScreenSource, ShareMode, ShareQuality, SharedSound, SoundTarget, VoiceDirective, VoiceError,
    VoiceOutput, VoiceOutputKind, VoiceOwner, output_channel, test_security,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::time::Instant;

const A: &str = "device-a";

fn server() -> FakeServer {
    let s = FakeServer::new();
    s.add_account(A, 7, "me");
    s
}

fn start() -> (Client, Arc<FakeVoiceEngine>) {
    let (tx, rx) = output_channel();
    let engine = Arc::new(FakeVoiceEngine::new(tx));
    let client = Client::start(engine.clone(), rx, ClientTimings::default(), || {}).unwrap();
    (client, engine)
}

fn params(server: &FakeServer) -> ConnectParams {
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

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(100)).await;
}

/// A call held in channel 10.
async fn held(server: &FakeServer, h: &ClientHandle) -> (SessionId, VoiceOwner) {
    let sid = h.connect(params(server)).await.unwrap();
    let state = h.connection_state(sid).unwrap();
    until("connected", || {
        matches!(*state.borrow(), ConnectionState::Connected { .. })
    })
    .await;
    h.set_voice_security(sid, test_security(UserId::new(7).unwrap()))
        .unwrap();
    h.join_voice(sid, ChannelId::new(10).unwrap()).unwrap();
    until("held", || owner(h, sid).is_some()).await;
    (sid, owner(h, sid).unwrap())
}

fn owner(h: &ClientHandle, sid: SessionId) -> Option<VoiceOwner> {
    match h.ownership(sid) {
        CallOwnership::HeldHere(owner) => Some(owner),
        _ => None,
    }
}

async fn emit(engine: &FakeVoiceEngine, owner: VoiceOwner, kind: VoiceOutputKind) {
    engine.emit(VoiceOutput { owner, kind }).await.unwrap();
    settle().await;
}

async fn screen(engine: &FakeVoiceEngine, owner: VoiceOwner, state: ScreenShareState) {
    emit(engine, owner, VoiceOutputKind::ScreenShare(state)).await;
}

const SHARE: ScreenShare = ScreenShare {
    source: ScreenSource::Window {
        window: 7,
        process: 9,
    },
    quality: ShareQuality::High,
    mode: ShareMode::Detail,
    fps: 30,
    cursor: true,
    copy: false,
};

const SOUND: SoundTarget = SoundTarget::Window {
    window: 7,
    process: 9,
};

/// What the engine was told to share in `of`'s call since the last look: the
/// pictures, and their sound.
#[derive(Debug, PartialEq)]
enum Asked {
    Screen(Option<ScreenShare>),
    Sound(Option<SoundTarget>),
}

fn asked(engine: &FakeVoiceEngine, of: VoiceOwner) -> Vec<Asked> {
    let of = |d| match d {
        VoiceDirective::ShareScreen { owner, share } if owner == of => Some(Asked::Screen(share)),
        VoiceDirective::ShareSound {
            owner,
            sound: SharedSound::Stream,
            target,
        } if owner == of => Some(Asked::Sound(target)),
        _ => None,
    };
    engine
        .take_directives()
        .into_iter()
        .filter_map(of)
        .collect()
}

fn on() -> [Asked; 2] {
    [Asked::Screen(Some(SHARE)), Asked::Sound(Some(SOUND))]
}

fn off() -> [Asked; 2] {
    [Asked::Screen(None), Asked::Sound(None)]
}

fn frames(server: &FakeServer) -> Vec<Value> {
    server.client_frames_of(A, "voice_screenshare")
}

fn told(server: &FakeServer) -> Vec<bool> {
    let enabled = |f: &Value| f["payload"]["enabled"].as_bool().unwrap();
    frames(server).iter().map(enabled).collect()
}

/// The server hears of a screen others can see, not of one that starts, and
/// of the end; the status shows each step. Without a call nothing happens.
#[tokio::test(start_paused = true)]
async fn the_server_is_told_once_the_screen_is_sent() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    h.share_screen(Some(SHARE), true);
    let (_, call) = held(&server, &h).await;
    assert_eq!(asked(&engine, call), [], "a call starts without it");
    h.share_screen(Some(SHARE), true);
    assert_eq!(asked(&engine, call), on());
    screen(&engine, call, ScreenShareState::Starting).await;
    assert!(told(&server).is_empty());
    let status = h.call_status();
    assert!(matches!(&*status.borrow(), CallStatus::Held { media, .. }
        if media.screen == ScreenShareState::Starting));
    screen(&engine, call, ScreenShareState::On).await;
    // Another quality: it stays on for the others.
    screen(&engine, call, ScreenShareState::Starting).await;
    screen(&engine, call, ScreenShareState::On).await;
    assert_eq!(told(&server), [true]);
    assert!(server.client_frames_of(A, "voice_camera").is_empty());
    // The whole screen has the sound of everything.
    let whole = ScreenShare {
        source: ScreenSource::Screen { monitor: 1 },
        ..SHARE
    };
    h.share_screen(Some(whole), true);
    let everything = Asked::Sound(Some(SoundTarget::Everything));
    assert_eq!(
        asked(&engine, call),
        [Asked::Screen(Some(whole)), everything]
    );
    h.share_screen(None, true);
    assert_eq!(asked(&engine, call), off());
    screen(&engine, call, ScreenShareState::Off).await;
    assert_eq!(told(&server), [true, false]);
    h.shutdown().await;
}

/// A screen the server does not take goes off with its sound, and the reason
/// is told once.
#[tokio::test(start_paused = true)]
async fn a_refused_screen_goes_off_with_its_sound() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let mut notices = h.take_voice_notices().unwrap();
    let (sid, call) = held(&server, &h).await;
    h.share_screen(Some(SHARE), true);
    screen(&engine, call, ScreenShareState::On).await;
    assert_eq!(asked(&engine, call), on());
    let error = json!({"type": "error", "id": frames(&server)[0]["id"],
        "payload": {"code": "VIDEO_LIMIT", "message": "no"}});
    server.inject_to(A, &error.to_string());
    settle().await;
    assert_eq!(asked(&engine, call), off());
    assert_eq!(
        notices.try_recv().unwrap(),
        VoiceNotice::ScreenShareRefused {
            session: sid,
            channel: call.channel,
            code: Some(WsErrorCode::VideoLimit),
        }
    );
    screen(&engine, call, ScreenShareState::Off).await;
    assert_eq!(told(&server), [true], "the server never had it on");
    h.shutdown().await;
}

/// Older servers do not say which frame they refuse. Turning the camera off
/// is never refused, so it was the screen.
#[tokio::test(start_paused = true)]
async fn a_refusal_without_an_id_is_for_what_was_turned_on() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let mut notices = h.take_voice_notices().unwrap();
    let (_, call) = held(&server, &h).await;
    emit(&engine, call, VoiceOutputKind::Camera(CameraState::On)).await;
    h.share_screen(Some(SHARE), false);
    screen(&engine, call, ScreenShareState::On).await;
    emit(&engine, call, VoiceOutputKind::Camera(CameraState::Off)).await;
    asked(&engine, call);
    let error = json!({"type": "error", "payload": {"code": "VIDEO_LIMIT", "message": "no"}});
    server.inject_to(A, &error.to_string());
    settle().await;
    assert_eq!(asked(&engine, call), off());
    assert!(matches!(
        notices.try_recv(),
        Ok(VoiceNotice::ScreenShareRefused { .. })
    ));
    h.shutdown().await;
}

/// A window that closes takes its sound along. One picked just before the
/// engine said so keeps its own.
#[tokio::test(start_paused = true)]
async fn a_screen_that_ends_by_itself_takes_its_sound_along() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let mut notices = h.take_voice_notices().unwrap();
    let (_, call) = held(&server, &h).await;
    h.share_screen(Some(SHARE), true);
    screen(&engine, call, ScreenShareState::On).await;
    assert_eq!(asked(&engine, call), on());
    let gone = || VoiceOutputKind::Error(VoiceError::ScreenShare(ScreenShareProblem::Gone));
    emit(&engine, call, gone()).await;
    assert_eq!(asked(&engine, call), [Asked::Sound(None)]);
    assert_eq!(
        notices.try_recv().unwrap(),
        VoiceNotice::ScreenShare(ScreenShareProblem::Gone)
    );
    screen(&engine, call, ScreenShareState::Off).await;
    assert_eq!(told(&server), [true, false]);

    h.share_screen(Some(SHARE), true);
    emit(&engine, call, gone()).await;
    screen(&engine, call, ScreenShareState::Off).await;
    asked(&engine, call);
    screen(&engine, call, ScreenShareState::Starting).await;
    assert_eq!(asked(&engine, call), [Asked::Sound(Some(SOUND))]);

    // The user picked nothing in the desktop's dialog, and knows that.
    let declined = VoiceError::ScreenShare(ScreenShareProblem::Declined);
    while notices.try_recv().is_ok() {}
    emit(&engine, call, VoiceOutputKind::Error(declined)).await;
    assert_eq!(asked(&engine, call), [Asked::Sound(None)]);
    assert!(notices.try_recv().is_err());
    h.shutdown().await;
}

/// The server restarts during a call: the call that is joined again shares
/// the screen with its sound, as the user last wanted it, and the server is
/// told anew. The next call the user joins starts without.
#[tokio::test(start_paused = true)]
async fn the_screen_is_back_after_a_lost_call_only() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let (sid, call) = held(&server, &h).await;
    h.share_screen(Some(SHARE), true);
    screen(&engine, call, ScreenShareState::On).await;
    server.restart_notice(2, 1_000);
    settle().await;
    server.restart_process(0);
    until("rejoined", || owner(&h, sid).is_some_and(|o| o != call)).await;
    let again = owner(&h, sid).unwrap();
    assert_eq!(asked(&engine, again), on());
    screen(&engine, again, ScreenShareState::On).await;
    assert_eq!(told(&server), [true, true]);

    h.join_voice(sid, ChannelId::new(11).unwrap()).unwrap();
    until("switched", || owner(&h, sid).is_some_and(|o| o != again)).await;
    let other = owner(&h, sid).unwrap();
    settle().await;
    assert_eq!(asked(&engine, other), []);
    h.shutdown().await;
}

/// Edge case: the user stops the screen while a lost call is joined again.
/// The status says that it would be back, and it is not.
#[tokio::test(start_paused = true)]
async fn a_screen_stopped_while_the_call_is_lost_stays_off() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let (sid, call) = held(&server, &h).await;
    h.share_screen(Some(SHARE), true);
    screen(&engine, call, ScreenShareState::On).await;
    server.script(|s| s.hold_voice_joins = true);
    server.restart_notice(2, 1_000);
    settle().await;
    server.restart_process(0);
    let resumes = || match &*h.call_status().borrow() {
        CallStatus::Joining { resumes, .. } => Some(resumes.screen),
        _ => None,
    };
    until("joining again", || resumes().is_some()).await;
    assert_eq!(resumes(), Some(true));
    h.share_screen(None, false);
    assert_eq!(resumes(), Some(false));
    server.release_voice_joins();
    until("rejoined", || owner(&h, sid).is_some_and(|o| o != call)).await;
    let again = owner(&h, sid).unwrap();
    settle().await;
    assert_eq!(asked(&engine, again), []);
    h.shutdown().await;
}

/// The engine hears whether somebody watches this user's screen, for a
/// share and when that changes; the status has all who watch and listen.
#[tokio::test(start_paused = true)]
async fn the_engine_knows_whether_somebody_watches() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let (_, call) = held(&server, &h).await;
    let watched = || {
        let of = |d| match d {
            VoiceDirective::ScreenWatched { owner, watched } if owner == call => Some(watched),
            _ => None,
        };
        let all = engine.take_directives().into_iter();
        all.filter_map(of).collect::<Vec<_>>()
    };
    let frame = async |kind: &str, payload: Value| {
        server.inject_to(A, &json!({"type": kind, "payload": payload}).to_string());
        settle().await;
    };
    for user in [2, 3] {
        let row = json!({"channel_id": 10, "user_id": user, "username": "b", "muted": false,
            "deafened": false, "camera": false, "screenshare": false,
            "server_muted": false, "server_deafened": false});
        frame("voice_state", row).await;
    }
    assert_eq!(watched(), [false; 0], "nothing is shared");
    h.share_screen(Some(SHARE), false);
    assert_eq!(watched(), [false]);
    frame("voice_watching", json!({"user_id": 2, "user_ids": [3]})).await;
    assert_eq!(watched(), [false; 0], "somebody else's");
    frame("voice_watching", json!({"user_id": 3, "user_ids": [2, 7]})).await;
    frame(
        "voice_watching",
        json!({"user_id": 2, "user_ids": [7], "music_id": 3}),
    )
    .await;
    assert_eq!(watched(), [true]);
    let status = h.call_status().borrow().clone();
    let CallStatus::Held { media, .. } = status else {
        panic!("no call");
    };
    let sets: Vec<_> = media.watching.iter().map(|w| w.user_id.get()).collect();
    assert_eq!(sets, [2, 3]);
    assert_eq!(media.watching[0].music_id, UserId::new(3));
    frame("voice_leave", json!({"channel_id": 10, "user_id": 2})).await;
    assert_eq!(watched(), [false; 0]);
    frame("voice_watching", json!({"user_id": 3, "user_ids": [2]})).await;
    assert_eq!(watched(), [false]);
    h.shutdown().await;
}

/// A connection that drops for a moment changes nothing about who watches,
/// until the server says who does now.
#[tokio::test(start_paused = true)]
async fn who_watches_is_kept_over_a_short_drop() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let (sid, call) = held(&server, &h).await;
    let frame = async |kind: &str, payload: Value| {
        server.inject_to(A, &json!({"type": kind, "payload": payload}).to_string());
        settle().await;
    };
    for user in [2, 3] {
        let row = json!({"channel_id": 10, "user_id": user, "username": "b", "muted": false,
            "deafened": false, "camera": false, "screenshare": false,
            "server_muted": false, "server_deafened": false});
        frame("voice_state", row).await;
    }
    h.share_screen(Some(SHARE), false);
    frame("voice_watching", json!({"user_id": 2, "user_ids": [7]})).await;
    engine.take_directives();
    let mut status = h.call_status();
    let watching = |status: &CallStatus| match status {
        CallStatus::Held { media, .. } => {
            let users = media.watching.iter().map(|w| w.user_id.get());
            users.collect::<Vec<_>>()
        }
        _ => panic!("no call"),
    };
    assert_eq!(watching(&status.borrow_and_update()), [2]);

    let state = h.connection_state(sid).unwrap();
    let up = || matches!(*state.borrow(), ConnectionState::Connected { .. });
    server.cut_token(A);
    until("away", || !up()).await;
    until("back", up).await;
    // Every step on the way, not only the last one.
    let end = Instant::now() + Duration::from_secs(1);
    while let Ok(Ok(())) = tokio::time::timeout_at(end, status.changed()).await {
        assert_eq!(watching(&status.borrow_and_update()), [2]);
    }
    let roster = |watching: Value| json!({"channel_id": 10, "watching": watching});
    let three = json!([{"user_id": 3, "user_ids": [7]}]);
    frame("voice_roster", roster(three)).await;
    assert_eq!(watching(&status.borrow_and_update()), [3], "2 stopped");
    // One that comes with a join adds to what is known.
    frame("voice_roster", roster(json!([]))).await;
    assert_eq!(watching(&status.borrow_and_update()), [3]);
    let watched = |d: &VoiceDirective| matches!(d, VoiceDirective::ScreenWatched { owner, .. } if *owner == call);
    assert!(!engine.take_directives().iter().any(watched));
    h.shutdown().await;
}

/// The window picked in place of another is gone: the earlier one goes on in
/// the engine, and gets its own sound back. The user reads it once.
#[tokio::test(start_paused = true)]
async fn a_change_that_does_not_work_brings_the_earlier_share_back() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let mut notices = h.take_voice_notices().unwrap();
    let (_, call) = held(&server, &h).await;
    h.share_screen(Some(SHARE), true);
    screen(&engine, call, ScreenShareState::On).await;
    let whole = ScreenShare {
        source: ScreenSource::Screen { monitor: 1 },
        ..SHARE
    };
    h.share_screen(Some(whole), false);
    asked(&engine, call);
    let error = VoiceError::ScreenShareKept {
        picked: whole.source,
        kept: SHARE.source,
    };
    let kept = || VoiceOutputKind::Error(error.clone());
    emit(&engine, call, kept()).await;
    assert_eq!(asked(&engine, call), [Asked::Sound(Some(SOUND))]);
    assert_eq!(notices.try_recv().unwrap(), VoiceNotice::ScreenShareKept);
    let status = h.call_status();
    let went_back = |status: &CallStatus| match status {
        CallStatus::Held { media, .. } => media.share_kept,
        _ => None,
    };
    let both = Some((whole.source, SHARE.source));
    assert_eq!(went_back(&status.borrow()), both);
    assert_eq!(told(&server), [true]);

    // Said when something else was picked already: nothing changes.
    h.share_screen(Some(whole), false);
    let other = ScreenShare {
        source: ScreenSource::Screen { monitor: 2 },
        ..SHARE
    };
    h.share_screen(Some(other), false);
    asked(&engine, call);
    emit(&engine, call, kept()).await;
    assert_eq!(asked(&engine, call), []);
    assert!(notices.try_recv().is_err());
    assert_eq!(went_back(&status.borrow()), None);
    h.shutdown().await;
}
