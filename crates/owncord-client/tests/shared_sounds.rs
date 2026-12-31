//! The music and screen sounds of a call, between the user, the engine and
//! the server: what is shared, what is heard and how loud, and what comes
//! back when a call lost with the connection is joined again. The session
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

mod common;

use std::sync::Arc;

use owncord_client::settings::registry;
use owncord_client::{
    CallStatus, Client, ClientHandle, ClientTimings, PeerSound, PeerVolumeStore, SettingValue,
    TeardownKind, VoiceNotice,
};
use owncord_proto::{ChannelId, SessionId, UserId};
use owncord_testserver::FakeServer;
use owncord_voice_api::{
    DeviceKind, DeviceReport, DeviceStatus, EngineState, FakeVoiceEngine, PeerVolume, ShareRights,
    SharedSound, SoundShareProblem, SoundShareState, SoundSource, SoundTarget, VoiceDirective,
    VoiceError, VoiceOutputKind, VoiceOwner,
};
use serde_json::{Value, json};

use common::{
    A, ack_ended, connected, emit, held_call, held_with, owner, params, server, settle, start,
    until,
};

fn user(id: i64) -> UserId {
    UserId::new(id).unwrap()
}

fn source(id: i64, sound: SharedSound) -> SoundSource {
    let user = user(id);
    SoundSource { user, sound }
}

/// What `of`'s call was told to play, in order: user, sound and percent.
fn heard(engine: &FakeVoiceEngine, of: VoiceOwner) -> Vec<Vec<(i64, SharedSound, u16)>> {
    let of = |d| match d {
        VoiceDirective::Hear { owner, sounds } if owner == of => Some(
            sounds
                .iter()
                .map(|(s, v)| (s.user.get(), s.sound, v.percent()))
                .collect(),
        ),
        _ => None,
    };
    engine.directives().into_iter().filter_map(of).collect()
}

/// What `of`'s call was told to share, in order.
fn shared(engine: &FakeVoiceEngine, of: VoiceOwner) -> Vec<(SharedSound, bool)> {
    let of = |d| match d {
        VoiceDirective::ShareSound {
            owner,
            sound,
            target,
        } if owner == of => Some((sound, target.is_some())),
        _ => None,
    };
    engine.directives().into_iter().filter_map(of).collect()
}

fn watches(server: &FakeServer) -> Vec<Value> {
    let frames = server.client_frames_of(A, "voice_watch");
    frames.iter().map(|f| f["payload"].clone()).collect()
}

async fn restart(server: &FakeServer, h: &ClientHandle, sid: SessionId) -> VoiceOwner {
    restart_with(server, h, sid, || {}).await
}

/// The call is lost, the user does `meanwhile`, and it is joined again.
async fn restart_with(
    server: &FakeServer,
    h: &ClientHandle,
    sid: SessionId,
    meanwhile: impl FnOnce(),
) -> VoiceOwner {
    let before = owner(h, sid);
    server.script(|s| s.hold_voice_joins = true);
    server.restart_notice(2, 1_000);
    settle().await;
    server.restart_process(0);
    until("lost", || owner(h, sid).is_none()).await;
    meanwhile();
    settle().await;
    server.release_voice_joins();
    until("rejoined", || {
        owner(h, sid).is_some_and(|o| Some(o) != before)
    })
    .await;
    settle().await;
    owner(h, sid).unwrap()
}

/// A server that is removed and added again plays its screens as at first;
/// those of another server stay as they were.
#[tokio::test(start_paused = true)]
async fn a_removed_server_forgets_how_loud_its_screens_were() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let connect = async |host: &str| {
        let mut params = params(&server, A);
        let policy = owncord_transport::AddrPolicy::default();
        params.server = Some(owncord_transport::ServerAddr::parse(host, policy).unwrap());
        let sid = h.connect(params).await.unwrap();
        connected(&h, sid).await;
        sid
    };
    let screen = source(5, SharedSound::Stream);
    for host in ["https://a.example.org", "https://b.example.org"] {
        let sid = connect(host).await;
        h.set_shared_sound_muted(sid, screen, true);
        assert!(h.shared_sound(sid, screen).muted);
        let _ = h.teardown(sid, TeardownKind::SignOut).await;
        ack_ended(&h);
    }
    h.forget_peer_volumes("a.example.org");
    for (host, muted) in [
        ("https://a.example.org", false),
        ("https://b.example.org", true),
    ] {
        let sid = connect(host).await;
        assert_eq!(h.shared_sound(sid, screen).muted, muted, "{host}");
        let _ = h.teardown(sid, TeardownKind::SignOut).await;
        ack_ended(&h);
    }
    h.shutdown().await;
}

/// A muted screen is muted again after a restart of the app where the user
/// chose so, and only there.
#[tokio::test(start_paused = true)]
async fn a_muted_stream_is_remembered_where_the_user_wants_it() {
    use SharedSound::Stream;
    let server = server();
    let store = Arc::new(PeerVolumeStore::default());
    let run = async |remember: bool| {
        let (client, engine) = start(ClientTimings::default());
        let h = client.handle();
        h.set_peer_volumes(Arc::clone(&store));
        let on = SettingValue::Bool(remember);
        h.settings()
            .set(registry::REMEMBER_MUTED_STREAMS, on)
            .unwrap();
        let mut params = params(&server, A);
        let policy = owncord_transport::AddrPolicy::default();
        let addr = owncord_transport::ServerAddr::parse("https://a.example.org", policy);
        params.server = Some(addr.unwrap());
        let (sid, call) = held_with(params, &h).await;
        h.set_voice_watching(vec![user(5)]);
        settle().await;
        let first = heard(&engine, call).pop().unwrap();
        (client, sid, first)
    };
    let end = async |client: Client| client.handle().shutdown().await;

    let (client, sid, first) = run(false).await;
    assert_eq!(first, [(5, Stream, 100)]);
    client
        .handle()
        .set_shared_sound_muted(sid, source(5, Stream), true);
    end(client).await;
    let (client, sid, first) = run(true).await;
    assert_eq!(first, [(5, Stream, 100)], "it was off then");
    let h = client.handle();
    h.set_shared_sound_muted(sid, source(5, Stream), true);
    end(client).await;

    let (client, sid, first) = run(true).await;
    assert_eq!(first, [(5, Stream, 0)]);
    let h = client.handle();
    assert!(h.shared_sound(sid, source(5, Stream)).muted);
    end(client).await;
    let (client, _, first) = run(false).await;
    assert_eq!(first, [(5, Stream, 100)]);
    end(client).await;
    let (client, sid, _) = run(true).await;
    let loud = PeerSound::from(PeerVolume::new(60));
    client
        .handle()
        .set_shared_sound(sid, source(5, Stream), loud);
    end(client).await;
    let (client, _, first) = run(true).await;
    assert_eq!(first, [(5, Stream, 100)], "the mute ended");
    end(client).await;
}

/// The sound of a screen plays while it is watched, music of one person at
/// a time; the server hears both, and the volume the user set holds.
#[tokio::test(start_paused = true)]
async fn what_is_watched_and_listened_to_is_heard() {
    use SharedSound::{Music, Stream};
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    h.listen_to_music(Some(user(3)));
    let (sid, call) = held_call(&server, &h).await;
    settle().await;
    assert!(heard(&engine, call).is_empty(), "nothing asked in the call");
    assert!(watches(&server).is_empty());

    h.set_voice_watching(vec![user(5)]);
    h.listen_to_music(Some(user(3)));
    settle().await;
    let last = watches(&server).pop().unwrap();
    assert_eq!(last["user_ids"], json!([5]));
    assert_eq!(last["music_id"], json!(3));

    let quiet = PeerSound::from(PeerVolume::new(40));
    h.set_shared_sound(sid, source(3, Music), quiet);
    assert_eq!(h.shared_sound(sid, source(3, Music)), quiet);
    assert_eq!(h.shared_sound(sid, source(3, Stream)), PeerSound::DEFAULT);
    h.listen_to_music(Some(user(4)));
    h.set_voice_watching(Vec::new());
    h.listen_to_music(None);
    settle().await;
    assert_eq!(
        heard(&engine, call),
        [
            vec![(5, Stream, 100)],
            vec![(5, Stream, 100), (3, Music, 100)],
            vec![(5, Stream, 100), (3, Music, 40)],
            vec![(5, Stream, 100), (4, Music, 100)],
            vec![(4, Music, 100)],
            vec![],
        ]
    );
    h.shutdown().await;
}

/// A call lost with the connection goes on with the shared music and the
/// one listened to; the next call the user joins starts without.
#[tokio::test(start_paused = true)]
async fn music_is_back_after_a_lost_call_only() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    h.share_sound(SharedSound::Music, Some(SoundTarget::Everything));
    let (sid, call) = held_call(&server, &h).await;
    assert!(shared(&engine, call).is_empty(), "a call starts without");
    h.share_sound(SharedSound::Music, Some(SoundTarget::Everything));
    h.listen_to_music(Some(user(3)));
    settle().await;

    let again = restart(&server, &h, sid).await;
    assert_eq!(shared(&engine, again), [(SharedSound::Music, true)]);
    assert_eq!(heard(&engine, again), [[(3, SharedSound::Music, 100)]]);
    assert_eq!(watches(&server).pop().unwrap()["music_id"], json!(3));

    // Stopped by itself: it does not come back.
    let gone = VoiceError::SoundShare(SharedSound::Music, SoundShareProblem::AppGone);
    emit(&engine, again, VoiceOutputKind::Error(gone)).await;
    let third = restart(&server, &h, sid).await;
    assert!(shared(&engine, third).is_empty());
    assert_eq!(heard(&engine, third).len(), 1);

    h.share_sound(SharedSound::Music, Some(SoundTarget::Everything));
    h.join_voice(sid, ChannelId::new(11).unwrap()).unwrap();
    until("switched", || owner(&h, sid).is_some_and(|o| o != third)).await;
    let other = owner(&h, sid).unwrap();
    settle().await;
    assert!(shared(&engine, other).is_empty());
    assert!(heard(&engine, other).is_empty());
    h.shutdown().await;
}

/// Edge case: what the user stops, picks or turns down while a lost call is
/// joined again counts for that call.
#[tokio::test(start_paused = true)]
async fn what_the_user_does_while_a_call_is_lost_counts() {
    use SharedSound::{Music, Stream};
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let (sid, call) = held_call(&server, &h).await;
    h.share_sound(Music, Some(SoundTarget::Everything));
    h.listen_to_music(Some(user(3)));
    settle().await;
    assert_eq!(heard(&engine, call).len(), 1);

    let resumes = || match &*h.call_status().borrow() {
        CallStatus::Joining { resumes, .. } => resumes.music,
        other => panic!("{other:?}"),
    };
    let again = restart_with(&server, &h, sid, || {
        assert!(resumes(), "the user can stop it");
        h.share_sound(Music, None);
        assert!(!resumes());
        h.share_sound(Stream, Some(SoundTarget::Everything));
        h.listen_to_music(None);
    })
    .await;
    assert_eq!(shared(&engine, again), [(Stream, true)]);
    assert!(heard(&engine, again).is_empty());
    h.shutdown().await;
}

/// Edge case: the app picked first quits just as another one is picked. The
/// one picked last comes back with a lost call.
#[tokio::test(start_paused = true)]
async fn a_late_problem_does_not_end_the_sound_picked_since() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let (sid, call) = held_call(&server, &h).await;
    let music = SharedSound::Music;
    h.share_sound(music, Some(SoundTarget::Everything));
    let gone = VoiceError::SoundShare(music, SoundShareProblem::AppGone);
    let state = |state| VoiceOutputKind::SoundShare(music, state);
    emit(&engine, call, VoiceOutputKind::Error(gone)).await;
    emit(&engine, call, state(SoundShareState::Off)).await;
    emit(&engine, call, state(SoundShareState::Starting)).await;
    let again = restart(&server, &h, sid).await;
    assert_eq!(shared(&engine, again), [(music, true)]);
    h.shutdown().await;
}

/// The status shows what this user shares and what the others do, and a
/// share that stops by itself is told.
#[tokio::test(start_paused = true)]
async fn shares_and_their_problems_are_shown() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let mut notices = h.take_voice_notices().unwrap();
    let (_, call) = held_call(&server, &h).await;
    let music = SharedSound::Music;
    let theirs: Arc<[_]> = Arc::from([source(3, music)]);
    let on = VoiceOutputKind::SoundShare(music, SoundShareState::On);
    emit(&engine, call, on).await;
    emit(&engine, call, VoiceOutputKind::SharedSounds(theirs.clone())).await;
    let status = h.call_status();
    assert!(matches!(&*status.borrow(), CallStatus::Held { media, .. }
        if media.music == SoundShareState::On
            && media.share_sound == SoundShareState::Off
            && media.shared_sounds == theirs));
    let gone = SoundShareProblem::AppGone;
    let error = VoiceError::SoundShare(music, gone);
    emit(&engine, call, VoiceOutputKind::Error(error)).await;
    assert_eq!(
        notices.try_recv().unwrap(),
        VoiceNotice::SoundShare(music, gone)
    );
    h.shutdown().await;
}

/// The status shows what may not or cannot be sent, over a lost room too;
/// the next call starts without.
#[tokio::test(start_paused = true)]
async fn what_the_user_cannot_send_is_shown() {
    use DeviceStatus::{Failed, Missing, Refused, Switched, Working};
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let (sid, call) = held_call(&server, &h).await;
    let status = h.call_status();
    let now = || match &*status.borrow() {
        CallStatus::Held { media, .. } => (media.listen_only, media.no_microphone, media.rights),
        other => panic!("{other:?}"),
    };
    let all = ShareRights::default();
    assert_eq!(now(), (false, false, all));

    let rights = ShareRights {
        camera: false,
        ..all
    };
    emit(&engine, call, VoiceOutputKind::ShareRights(rights)).await;
    emit(&engine, call, VoiceOutputKind::ListenOnly(true)).await;
    for (kind, status, none) in [
        (DeviceKind::AudioOutput, Missing, false),
        (DeviceKind::AudioInput, Switched, false),
        (DeviceKind::AudioInput, Failed, true),
        (DeviceKind::AudioInput, Working, false),
        (DeviceKind::AudioInput, Refused, true),
        (DeviceKind::AudioInput, Missing, true),
    ] {
        let report = DeviceReport { kind, status };
        emit(&engine, call, VoiceOutputKind::Device(report)).await;
        assert_eq!(now(), (true, none, rights), "{report:?}");
    }
    let not_sent =
        || matches!(&*status.borrow(), CallStatus::Held { media, .. } if media.mic_not_sent);
    assert!(!not_sent());
    emit(&engine, call, VoiceOutputKind::MicrophoneNotSent(true)).await;
    let lost = VoiceOutputKind::State(EngineState::Reconnecting);
    emit(&engine, call, lost).await;
    assert_eq!(now(), (true, true, rights));
    assert!(not_sent());

    h.join_voice(sid, ChannelId::new(11).unwrap()).unwrap();
    until("the next call", || owner(&h, sid) != Some(call)).await;
    assert_eq!(now(), (false, false, all));
    assert!(!not_sent());
    h.shutdown().await;
}
