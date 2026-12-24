//! The user's camera between the engine and the server: told to the server
//! once it is sent, taken off when the server refuses it, back when a call
//! lost with the connection is, and under the server's video limit. The
//! session reaches the fake server in memory under paused tokio time
//! (G-120).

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

use owncord_client::settings::{SettingValue, registry};
use owncord_client::{CallStatus, Client, ClientHandle, ClientTimings, ConnectParams, VoiceNotice};
use owncord_core::{ConnectionState, SessionConfig};
use owncord_proto::{ChannelId, SessionId, UserId, WsErrorCode};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_voice_api::{
    CallOwnership, CameraProblem, CameraQuality, CameraState, DeviceId, FakeVoiceEngine,
    VideoFormat, VideoSettings, VoiceDirective, VoiceError, VoiceOutput, VoiceOutputKind,
    VoiceOwner, output_channel, test_security,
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

async fn camera(engine: &FakeVoiceEngine, owner: VoiceOwner, state: CameraState) {
    emit(engine, owner, VoiceOutputKind::Camera(state)).await;
}

async fn emit(engine: &FakeVoiceEngine, owner: VoiceOwner, kind: VoiceOutputKind) {
    engine.emit(VoiceOutput { owner, kind }).await.unwrap();
    settle().await;
}

/// What the engine was told about the camera of `of`'s call, in order.
fn asked(engine: &FakeVoiceEngine, of: VoiceOwner) -> Vec<bool> {
    let of = |d| match d {
        VoiceDirective::SetCamera { owner, on } if owner == of => Some(on),
        _ => None,
    };
    engine.directives().into_iter().filter_map(of).collect()
}

fn caps(engine: &FakeVoiceEngine, of: VoiceOwner) -> Vec<u64> {
    let of = |d| match d {
        VoiceDirective::SetVideoCap { owner, bps } if owner == of => Some(bps),
        _ => None,
    };
    engine.directives().into_iter().filter_map(of).collect()
}

fn frames(server: &FakeServer) -> Vec<Value> {
    server.client_frames_of(A, "voice_camera")
}

fn told(server: &FakeServer) -> Vec<bool> {
    let enabled = |f: &Value| f["payload"]["enabled"].as_bool().unwrap();
    frames(server).iter().map(enabled).collect()
}

fn refuse(server: &FakeServer, frame: &Value, code: &str) {
    let error = json!({"type": "error", "id": frame["id"],
        "payload": {"code": code, "message": "no"}});
    server.inject_to(A, &error.to_string());
}

/// The server hears of a camera the call sends, not of one that opens, and
/// of the end; the status shows each step. Without a call nothing happens.
#[tokio::test(start_paused = true)]
async fn the_server_is_told_once_the_camera_is_sent() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    h.set_voice_camera(true);
    let (_, call) = held(&server, &h).await;
    assert!(asked(&engine, call).is_empty(), "a call starts without it");
    h.set_voice_camera(true);
    assert_eq!(asked(&engine, call), [true]);
    camera(&engine, call, CameraState::Starting).await;
    assert!(told(&server).is_empty());
    let status = h.call_status();
    assert!(matches!(&*status.borrow(), CallStatus::Held { media, .. }
        if media.camera == CameraState::Starting));
    camera(&engine, call, CameraState::On).await;
    // The room is joined again: it stays on for the others.
    camera(&engine, call, CameraState::Starting).await;
    camera(&engine, call, CameraState::On).await;
    assert_eq!(told(&server), [true]);
    h.set_voice_camera(false);
    camera(&engine, call, CameraState::Off).await;
    assert_eq!(told(&server), [true, false]);
    assert_eq!(asked(&engine, call), [true, false]);
    h.shutdown().await;
}

/// The server takes two frames a second: more changes wait, and only the
/// last one goes.
#[tokio::test(start_paused = true)]
async fn many_changes_end_with_the_last() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let (_, call) = held(&server, &h).await;
    let started = Instant::now();
    for _ in 0..3 {
        camera(&engine, call, CameraState::On).await;
        camera(&engine, call, CameraState::Off).await;
    }
    camera(&engine, call, CameraState::On).await;
    assert_eq!(told(&server), [true, false], "{:?}", started.elapsed());
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(told(&server), [true, false, true]);
    h.shutdown().await;
}

/// A refused camera goes off, with the reason told once. A refusal of an
/// older frame says nothing about the camera on now, and one over the rate
/// limit is sent again.
#[tokio::test(start_paused = true)]
async fn a_refused_camera_goes_off() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let mut notices = h.take_voice_notices().unwrap();
    let (sid, call) = held(&server, &h).await;
    h.set_voice_camera(true);
    camera(&engine, call, CameraState::On).await;
    refuse(&server, &frames(&server)[0], "VIDEO_LIMIT");
    settle().await;
    assert_eq!(asked(&engine, call), [true, false]);
    assert_eq!(
        notices.try_recv().unwrap(),
        VoiceNotice::CameraRefused {
            session: sid,
            channel: call.channel,
            code: Some(WsErrorCode::VideoLimit),
        }
    );
    // The server never had it on.
    camera(&engine, call, CameraState::Off).await;
    assert_eq!(told(&server), [true]);

    tokio::time::sleep(Duration::from_secs(2)).await;
    h.set_voice_camera(true);
    camera(&engine, call, CameraState::On).await;
    refuse(&server, &frames(&server)[0], "VIDEO_LIMIT");
    settle().await;
    assert_eq!(asked(&engine, call), [true, false, true]);
    refuse(&server, &frames(&server)[1], "RATE_LIMITED");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(told(&server), [true, true, true]);
    assert_eq!(asked(&engine, call), [true, false, true], "it stays on");
    assert!(notices.try_recv().is_err());

    // An older server names no frame.
    let error = json!({"type": "error", "payload": {"code": "VIDEO_LIMIT", "message": "no"}});
    server.inject_to(A, &error.to_string());
    settle().await;
    assert_eq!(asked(&engine, call), [true, false, true, false]);
    assert!(notices.try_recv().is_ok());
    camera(&engine, call, CameraState::Off).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    h.set_voice_camera(true);
    camera(&engine, call, CameraState::On).await;
    assert_eq!(told(&server)[3..], [true]);

    // Turned off, and the server could not: told again.
    h.set_voice_camera(false);
    camera(&engine, call, CameraState::Off).await;
    refuse(&server, &frames(&server)[4], "INTERNAL");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(told(&server)[4..], [false, false]);
    // But not without end.
    for again in 5..9 {
        if let Some(frame) = frames(&server).get(again) {
            refuse(&server, frame, "INTERNAL");
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    assert_eq!(told(&server)[4..], [false, false, false]);
    h.shutdown().await;
}

/// The server hears whose screens are watched, only when that changes, and
/// again after a restart, which starts with nobody.
#[tokio::test(start_paused = true)]
async fn the_server_is_told_whose_screens_are_watched() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let watched = |server: &FakeServer| -> Vec<Value> {
        let frames = server.client_frames_of(A, "voice_watch");
        let users = |f: &Value| f["payload"]["user_ids"].clone();
        frames.iter().map(users).collect()
    };
    let users = |ids: &[i64]| ids.iter().map(|i| UserId::new(*i).unwrap()).collect();
    h.set_voice_watching(users(&[3]));
    let (_, call) = held(&server, &h).await;
    settle().await;
    assert!(watched(&server).is_empty(), "not in a call");

    h.set_voice_watching(users(&[5, 3, 5]));
    h.set_voice_watching(users(&[3, 5]));
    settle().await;
    assert_eq!(watched(&server), [json!([3, 5])]);
    // Over the server's rate the last one goes, later.
    for ids in [&[3][..], &[], &[5], &[3]] {
        h.set_voice_watching(users(ids));
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(watched(&server), [json!([3, 5]), json!([3])]);
    // The server keeps the list over a lost connection, so one that ended
    // meanwhile is told after it, too.
    server.cut_token(A);
    h.set_voice_watching(users(&[]));
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(watched(&server)[2..], [json!([])]);
    drop(engine);
    let _ = call;
    h.shutdown().await;
}

/// The server restarts during a call: the call that is joined again has the
/// camera on, and the server is told anew. The next call the user joins
/// starts without it.
#[tokio::test(start_paused = true)]
async fn the_camera_is_back_after_a_lost_call_only() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let (sid, call) = held(&server, &h).await;
    h.set_voice_camera(true);
    camera(&engine, call, CameraState::On).await;
    server.restart_notice(2, 1_000);
    settle().await;
    server.restart_process(0);
    until("rejoined", || owner(&h, sid).is_some_and(|o| o != call)).await;
    let again = owner(&h, sid).unwrap();
    assert_eq!(asked(&engine, again), [true]);
    camera(&engine, again, CameraState::On).await;
    assert_eq!(told(&server), [true, true]);

    h.join_voice(sid, ChannelId::new(11).unwrap()).unwrap();
    until("switched", || owner(&h, sid).is_some_and(|o| o != again)).await;
    let other = owner(&h, sid).unwrap();
    settle().await;
    assert!(asked(&engine, other).is_empty());
    h.shutdown().await;
}

/// Edge case: the user turns the camera off while a lost call is joined
/// again. The status says that it would be back, and it is not.
#[tokio::test(start_paused = true)]
async fn a_camera_stopped_while_the_call_is_lost_stays_off() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let (sid, call) = held(&server, &h).await;
    h.set_voice_camera(true);
    camera(&engine, call, CameraState::On).await;
    server.script(|s| s.hold_voice_joins = true);
    server.restart_notice(2, 1_000);
    settle().await;
    server.restart_process(0);
    let resumes = || match &*h.call_status().borrow() {
        CallStatus::Joining { resumes, .. } => Some(resumes.camera),
        _ => None,
    };
    until("joining again", || resumes().is_some()).await;
    assert_eq!(resumes(), Some(true));
    h.set_voice_camera(false);
    assert_eq!(resumes(), Some(false));
    server.release_voice_joins();
    until("rejoined", || owner(&h, sid).is_some_and(|o| o != call)).await;
    let again = owner(&h, sid).unwrap();
    settle().await;
    assert!(asked(&engine, again).is_empty());
    h.shutdown().await;
}

/// The server's video limit reaches each call from its start, and every
/// change of it the call held.
#[tokio::test(start_paused = true)]
async fn the_video_limit_reaches_the_call() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let (sid, call) = held(&server, &h).await;
    assert!(caps(&engine, call).is_empty(), "no limit");
    let limit = |bps: u64| {
        server.broadcast("video_bitrate_cap", json!({"max_video_bitrate": bps}));
    };
    limit(2_000_000);
    settle().await;
    limit(2_000_000);
    settle().await;
    assert_eq!(caps(&engine, call), [2_000_000]);
    h.join_voice(sid, ChannelId::new(11).unwrap()).unwrap();
    until("switched", || owner(&h, sid).is_some_and(|o| o != call)).await;
    let other = owner(&h, sid).unwrap();
    assert_eq!(caps(&engine, other), [2_000_000]);
    limit(0);
    settle().await;
    assert_eq!(caps(&engine, other), [2_000_000, 0]);
    h.shutdown().await;
}

/// What stops a camera reaches the user, and the video settings the engine.
#[tokio::test(start_paused = true)]
async fn camera_problems_and_settings_pass_through() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let mut notices = h.take_voice_notices().unwrap();
    let (_, call) = held(&server, &h).await;
    let busy = VoiceError::Camera(CameraProblem::Busy);
    emit(&engine, call, VoiceOutputKind::Error(busy)).await;
    assert_eq!(
        notices.try_recv().unwrap(),
        VoiceNotice::Camera(CameraProblem::Busy)
    );
    let settings = h.settings();
    let text = |v: &str| SettingValue::Text(Arc::from(v));
    settings
        .set_many(&[
            (registry::CAMERA_QUALITY, text("high")),
            (registry::VIDEO_FORMAT, text("vp9")),
        ])
        .unwrap();
    settle().await;
    let want = VideoSettings {
        camera: CameraQuality::High,
        format: Some(VideoFormat::Vp9),
    };
    assert!(
        engine
            .directives()
            .iter()
            .any(|d| matches!(d, VoiceDirective::SetVideo(v) if *v == want))
    );
    h.shutdown().await;
}

/// The camera picked during the call does not work, and the one before it
/// goes on: that is the chosen one again, except after another choice.
#[tokio::test(start_paused = true)]
async fn a_camera_that_does_not_work_is_not_the_chosen_one_any_more() {
    let server = server();
    let (client, engine) = start();
    let h = client.handle();
    let mut notices = h.take_voice_notices().unwrap();
    let (_, call) = held(&server, &h).await;
    let settings = h.settings();
    let pick = |id: &str| {
        let value = SettingValue::Text(Arc::from(id));
        settings.set(registry::CAMERA_DEVICE, value).unwrap();
    };
    let id = |id: &str| Some(DeviceId(Arc::from(id)));
    let kept = |wanted, kept| VoiceOutputKind::Error(VoiceError::CameraKept { wanted, kept });
    pick("broken");
    emit(&engine, call, kept(id("broken"), id("good"))).await;
    assert_eq!(notices.try_recv().unwrap(), VoiceNotice::CameraKept);
    assert_eq!(settings.text(registry::CAMERA_DEVICE), "good");
    pick("third");
    emit(&engine, call, kept(id("broken"), id("good"))).await;
    assert_eq!(settings.text(registry::CAMERA_DEVICE), "third");
    // The system's choice was the one before.
    emit(&engine, call, kept(id("third"), None)).await;
    assert_eq!(settings.text(registry::CAMERA_DEVICE), "");
    h.shutdown().await;
}
