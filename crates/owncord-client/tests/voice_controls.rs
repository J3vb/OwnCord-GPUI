//! The user's controls in a call: volumes, mute and deafen, audio settings,
//! the microphone watch, the call status, a moderator's mute and deafen.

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
    A, ack_ended, ch, connect_owners, connected, connects, controls_of, fill_commands, held,
    own_row, params, server, start, uid, until,
};
use std::sync::Arc;
use std::time::Duration;

use owncord_client::settings::{SettingValue, registry};
use owncord_client::{CallStatus, ClientTimings, TeardownKind};
use owncord_core::VoiceSignal;
use owncord_proto::payloads::VoiceStateRow;
use owncord_testserver::FakeServer;
use owncord_voice_api::{
    CallOwnership, DeviceId, DeviceSelection, EngineState, MicLevel, MicPreview, SharedSound,
    SoundSource, TalkGate, VoiceDirective, VoiceOutput, VoiceOutputKind, test_security,
};

/// Volumes belong to the server: every later session on it starts its calls
/// with them, and a session on another server does not see them.
#[tokio::test(start_paused = true)]
async fn volumes_are_kept_for_the_server_across_sessions() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let store = Arc::new(owncord_client::PeerVolumeStore::default());
    h.set_peer_volumes(Arc::clone(&store));
    let on = |host: &str| {
        let mut p = params(&server, A);
        p.server = Some(
            owncord_transport::ServerAddr::parse(host, owncord_transport::AddrPolicy::default())
                .unwrap(),
        );
        p
    };
    let sid = h.connect(on("https://a.example.org")).await.unwrap();
    connected(&h, sid).await;
    let volume = owncord_voice_api::PeerVolume::new(40);
    h.set_peer_volume(sid, uid(8), volume).unwrap();
    // So does how loud their music plays; a screen's sound does not.
    let of = |sound| SoundSource {
        user: uid(8),
        sound,
    };
    let quiet = owncord_voice_api::PeerVolume::new(15).into();
    h.set_shared_sound(sid, of(SharedSound::Music), quiet);
    h.set_shared_sound(sid, of(SharedSound::Stream), quiet);
    let _ = h.teardown(sid, TeardownKind::SignOut).await;
    ack_ended(&h);
    assert_eq!(
        h.peer_sound(sid, uid(8)),
        owncord_client::PeerSound::DEFAULT,
        "the session is gone"
    );

    let sid = h.connect(on("https://a.example.org")).await.unwrap();
    connected(&h, sid).await;
    let sound = |muted| owncord_client::PeerSound { volume, muted };
    assert_eq!(h.peer_sound(sid, uid(8)), sound(false));
    assert_eq!(h.shared_sound(sid, of(SharedSound::Music)), quiet);
    let saved = store.server("a.example.org");
    assert_eq!(saved.music(uid(8)), quiet);
    // A mute on this device plays nothing and keeps the volume.
    h.set_peer_muted(sid, uid(8), true).unwrap();
    assert_eq!(h.peer_sound(sid, uid(8)), sound(true));
    assert_eq!(sound(true).heard().percent(), 0);
    h.set_peer_muted(sid, uid(8), false).unwrap();
    assert_eq!(h.peer_sound(sid, uid(8)), sound(false));
    // Someone turned down to nothing is heard again too.
    let silent = owncord_voice_api::PeerVolume::new(0);
    h.set_peer_volume(sid, uid(9), silent).unwrap();
    h.set_peer_muted(sid, uid(9), false).unwrap();
    assert_eq!(
        h.peer_sound(sid, uid(9)),
        owncord_client::PeerSound::DEFAULT
    );
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("held", || connects(&engine) == 1).await;
    let owner = connect_owners(&engine)[0];
    assert!(controls_of(&engine, owner).contains(&"volumes 8=40".to_owned()));
    // An import during the call is heard in it.
    let theirs = owncord_persist::SavedVolume {
        user: 12,
        percent: 30,
        muted: false,
    };
    let file = owncord_persist::PeerVolumeFile {
        servers: [("a.example.org".to_owned(), vec![theirs])].into(),
        ..Default::default()
    };
    assert_eq!(store.import(&file), 1);
    h.peer_volumes_imported();
    until("the imported volume", || {
        controls_of(&engine, owner).contains(&"volumes 12=30 8=40".to_owned())
    })
    .await;
    let _ = h.teardown(sid, TeardownKind::SignOut).await;
    ack_ended(&h);

    let other = h.connect(on("https://b.example.org")).await.unwrap();
    assert_eq!(
        h.peer_sound(other, uid(8)),
        owncord_client::PeerSound::DEFAULT
    );
    h.shutdown().await;
}

fn self_frames(server: &FakeServer) -> Vec<String> {
    server
        .client_frames_of_any(A, &["voice_mute", "voice_deafen"])
        .into_iter()
        .map(|f| {
            let key = if f["type"] == "voice_mute" {
                "muted"
            } else {
                "deafened"
            };
            format!("{key}={}", f["payload"][key])
        })
        .collect()
}

/// The user's own mute and deafen reach the server only while a call is
/// held: toggles out of a call send nothing; a join restates what differs
/// from the server's fresh row; toggles in the call go out at once.
#[tokio::test(start_paused = true)]
async fn own_mute_and_deafen_reach_the_server_while_in_a_call() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_muted(true);
    h.set_voice_muted(false);
    h.set_voice_muted(true);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(self_frames(&server).is_empty(), "no call, no frame");
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("restated", || !self_frames(&server).is_empty()).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        self_frames(&server),
        ["muted=true"],
        "a fresh row is unmuted: only the mute"
    );
    h.set_voice_deafened(true);
    h.set_voice_muted(false);
    until("sent", || self_frames(&server).len() == 3).await;
    assert_eq!(
        self_frames(&server),
        ["muted=true", "deafened=true", "muted=false"]
    );
    h.leave_voice(sid);
    h.set_voice_deafened(false);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(self_frames(&server).len(), 3, "left: nothing more");
    h.shutdown().await;
}

/// Edge case 1: the user deafens while the call's media reconnects and
/// the frame cannot be written. The engine gets the deafen at once and the
/// panel still shows the call reconnecting; the server learns it from the
/// restate after the next roster shows its row out of date, once, and a
/// moderator's deafen is never restated as the user's own.
#[tokio::test(start_paused = true)]
async fn a_deafen_while_the_call_reconnects_reaches_the_server_after_the_roster() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let status = h.call_status();
    engine
        .emit(VoiceOutput {
            owner,
            kind: VoiceOutputKind::State(EngineState::Reconnecting),
        })
        .await
        .unwrap();
    until("reconnecting", || {
        matches!(&*status.borrow(), CallStatus::Held { media, .. }
            if media.state == Some(EngineState::Reconnecting))
    })
    .await;
    // The session cannot take the frame: it is lost.
    fill_commands(&h, sid);
    h.set_voice_deafened(true);
    assert_eq!(
        controls_of(&engine, owner).last().map(String::as_str),
        Some("deafened=true"),
        "the engine has it at once"
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(server.client_frames_of(A, "voice_deafen").is_empty());
    // The roster after the reconnect still shows the row undeafened.
    let voice = h.voice();
    voice.on_signal(
        sid,
        VoiceSignal::Ready {
            me: uid(7),
            roster: vec![own_row(false, false)],
            after_restart: false,
            complete: true,
            away: Duration::ZERO,
        },
    );
    until("restated", || {
        !server.client_frames_of(A, "voice_deafen").is_empty()
    })
    .await;
    // The echo of that frame: nothing more to restate.
    voice.on_signal(
        sid,
        VoiceSignal::Ready {
            me: uid(7),
            roster: vec![own_row(true, false)],
            after_restart: false,
            complete: true,
            away: Duration::ZERO,
        },
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    let frames = server.client_frames_of(A, "voice_deafen");
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0]["payload"]["deafened"], true);
    assert!(matches!(&*status.borrow(), CallStatus::Held { media, .. }
        if media.state == Some(EngineState::Reconnecting)));
    // A moderator deafened the user, who undeafens: the engine follows,
    // the server is not asked to lift the moderator's deafen.
    voice.on_signal(
        sid,
        VoiceSignal::Ready {
            me: uid(7),
            roster: vec![own_row(true, true)],
            after_restart: false,
            complete: true,
            away: Duration::ZERO,
        },
    );
    h.set_voice_deafened(false);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(server.client_frames_of(A, "voice_deafen").len(), 1);
    h.shutdown().await;
}

/// Voice settings reach the engine as they change, in a call or not; what
/// a full engine refused is sent again at its latest value.
#[tokio::test(start_paused = true)]
async fn audio_settings_reach_the_engine_as_they_change() {
    let (client, engine) = start(ClientTimings::default());
    let settings = client.handle().settings();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        engine.take_directives().is_empty(),
        "defaults on both sides"
    );
    let volume = |v| settings.set(registry::INPUT_VOLUME, SettingValue::Int(v));
    volume(150).unwrap();
    let mic = DeviceSelection {
        input: Some(DeviceId(Arc::from("mic-1"))),
        ..DeviceSelection::default()
    };
    settings.set_voice(&mic).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let sent = engine.take_directives();
    assert!(
        matches!(&sent[..], [VoiceDirective::SetDevices(d), VoiceDirective::SetProcessing(p)]
            if *d == mic && p.input_volume.percent() == 150),
        "{sent:?}"
    );
    engine.set_busy(true);
    for v in [10, 20, 30] {
        volume(v).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    engine.set_busy(false);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let sent = engine.take_directives();
    assert!(
        matches!(&sent[..], [VoiceDirective::SetProcessing(p)] if p.input_volume.percent() == 30),
        "{sent:?}"
    );
    client.handle().shutdown().await;
}

/// Saved devices that load before the client's tasks first run reach the
/// engine before it watches the microphone, so it opens on the saved one.
#[tokio::test(start_paused = true)]
async fn a_saved_microphone_is_told_before_it_is_watched() {
    let (client, engine) = start(ClientTimings::default());
    let mic = DeviceSelection {
        input: Some(DeviceId(Arc::from("mic-1"))),
        ..DeviceSelection::default()
    };
    client.handle().settings().set_voice(&mic).unwrap();
    let _watch = client.handle().watch_microphone();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let sent = engine.take_directives();
    assert!(
        matches!(&sent[..], [VoiceDirective::SetDevices(d), VoiceDirective::PreviewMicrophone(MicPreview::Level)]
            if *d == mic),
        "{sent:?}"
    );
    client.handle().shutdown().await;
}

/// The test plays on the speakers until it is dropped; the level that the
/// page shows goes on, and only then the microphone closes.
#[tokio::test(start_paused = true)]
async fn a_microphone_test_goes_back_to_the_level_when_it_ends() {
    let (client, engine) = start(ClientTimings::default());
    let mut told = Vec::new();
    let mut next = async || {
        tokio::time::sleep(Duration::from_millis(100)).await;
        for sent in engine.take_directives() {
            match sent {
                VoiceDirective::PreviewMicrophone(what) => told.push(what),
                other => panic!("{other:?}"),
            }
        }
        std::mem::take(&mut told)
    };
    let watch = client.handle().watch_microphone();
    let test = client.handle().test_microphone();
    assert_eq!(next().await, [MicPreview::Hear]);
    assert!(!test.failed());
    engine.set_mic_preview_failed(true);
    assert!(test.failed(), "the page can say that it does not play");
    drop(test);
    assert_eq!(next().await, [MicPreview::Level]);
    drop(watch);
    assert_eq!(next().await, [MicPreview::Off]);
    client.handle().shutdown().await;
}

/// The microphone is watched from the first watcher to the last, and the
/// engine learns it once even when it was full.
#[tokio::test(start_paused = true)]
async fn the_microphone_is_watched_until_the_last_watcher_is_gone() {
    let (client, engine) = start(ClientTimings::default());
    let wait = || tokio::time::sleep(Duration::from_secs(2));
    engine.set_busy(true);
    let (one, two) = (
        client.handle().watch_microphone(),
        client.handle().watch_microphone(),
    );
    wait().await;
    engine.set_busy(false);
    wait().await;
    drop(one);
    wait().await;
    let sent = engine.take_directives();
    assert!(
        matches!(
            sent[..],
            [VoiceDirective::PreviewMicrophone(MicPreview::Level)]
        ),
        "{sent:?}"
    );
    assert_eq!(two.level(), None);
    let level = MicLevel {
        level_db: -30.0,
        threshold_db: Some(-40.0),
        open: true,
    };
    engine.set_mic_level(Some(level));
    assert_eq!(two.level(), Some(level));
    // A busy engine's queue does not hold up push-to-talk.
    engine.set_busy(true);
    let up = TalkGate::Released { delay_ms: 20 };
    client.handle().set_talk(up);
    assert_eq!(engine.talk(), up);
    engine.set_busy(false);
    drop(two);
    wait().await;
    let sent = engine.take_directives();
    assert!(
        matches!(
            sent[..],
            [VoiceDirective::PreviewMicrophone(MicPreview::Off)]
        ),
        "{sent:?}"
    );
    client.handle().shutdown().await;
}

/// A socket that comes back by replay gets no roster: a mute the user set
/// while it was down, which core could not write, is restated on the
/// resume.
#[tokio::test(start_paused = true)]
async fn a_mute_while_the_socket_is_down_is_restated_on_a_replay_resume() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(self_frames(&server).is_empty());
    server.cut_token(A);
    h.set_voice_muted(true);
    tokio::time::sleep(Duration::from_secs(1)).await;
    connected(&h, sid).await;
    until("restated", || {
        self_frames(&server).contains(&"muted=true".to_owned())
    })
    .await;
    assert_eq!(server.auth_count(), 2);
    assert_eq!(self_frames(&server), ["muted=true"]);
    assert_eq!(
        server.client_frames_of(A, "voice_join").len(),
        1,
        "resumed, not rejoined"
    );
    h.shutdown().await;
}

/// Own-state frames keep to the server's budget of two per kind per
/// second: a third waits for the window and then carries the latest value;
/// a change undone before then sends nothing.
#[tokio::test(start_paused = true)]
async fn own_state_frames_keep_to_the_servers_budget() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let _sid = held(&server, &h).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.set_voice_muted(true);
    h.set_voice_muted(false);
    h.set_voice_muted(true);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(self_frames(&server), ["muted=true", "muted=false"]);
    until("paced", || self_frames(&server).len() == 3).await;
    assert_eq!(self_frames(&server)[2], "muted=true");
    // Two more changes in a fresh window, then one undone before the next.
    tokio::time::sleep(Duration::from_secs(2)).await;
    h.set_voice_muted(false);
    h.set_voice_muted(true);
    h.set_voice_muted(false);
    h.set_voice_muted(true);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        self_frames(&server)[3..],
        ["muted=false", "muted=true"],
        "the server already has the latest"
    );
    h.shutdown().await;
}

fn moderated(
    muted: bool,
    deafened: bool,
    server_muted: bool,
    server_deafened: bool,
) -> VoiceStateRow {
    VoiceStateRow {
        muted,
        server_muted,
        ..own_row(deafened, server_deafened)
    }
}

/// A moderator's mute reaches the engine and its lift restores the user's
/// own mute: the mic opens only for a user who had not muted.
#[tokio::test(start_paused = true)]
async fn a_moderator_mute_holds_the_engine_until_lifted() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let voice = h.voice();
    let last_mute = || {
        controls_of(&engine, owner)
            .into_iter()
            .rfind(|c| c.starts_with("muted="))
    };
    voice.on_signal(
        sid,
        VoiceSignal::State(moderated(false, false, true, false)),
    );
    assert_eq!(last_mute().as_deref(), Some("muted=true"), "moderator mute");
    // The user's unmute is not the server's to take while it holds.
    h.set_voice_muted(false);
    assert_eq!(last_mute().as_deref(), Some("muted=true"));
    voice.on_signal(
        sid,
        VoiceSignal::State(moderated(false, false, false, false)),
    );
    assert_eq!(last_mute().as_deref(), Some("muted=false"), "lifted: open");

    // A user who muted first stays muted through the lift.
    h.set_voice_muted(true);
    voice.on_signal(sid, VoiceSignal::State(moderated(true, false, true, false)));
    let before = controls_of(&engine, owner).len();
    voice.on_signal(
        sid,
        VoiceSignal::State(moderated(true, false, false, false)),
    );
    assert_eq!(last_mute().as_deref(), Some("muted=true"));
    assert_eq!(
        controls_of(&engine, owner).len(),
        before,
        "nothing to change"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !self_frames(&server).contains(&"muted=false".to_owned()),
        "never asks the server to lift a moderator's mute"
    );
    h.shutdown().await;
}

/// A moderator's deafen reaches the engine; its lift, which also clears
/// the row's own deafen, keeps a deafen the user set before and restates
/// it to the server.
#[tokio::test(start_paused = true)]
async fn a_moderator_deafen_lift_keeps_the_users_own_deafen() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let voice = h.voice();
    voice.on_signal(sid, VoiceSignal::State(moderated(false, false, true, true)));
    let controls = controls_of(&engine, owner);
    assert!(
        controls.ends_with(&["muted=true".to_owned(), "deafened=true".to_owned()]),
        "{controls:?}"
    );
    // The lift with the user's own state undeafened: the engine opens.
    voice.on_signal(
        sid,
        VoiceSignal::State(moderated(false, false, false, false)),
    );
    let controls = controls_of(&engine, owner);
    assert!(
        controls.ends_with(&["muted=false".to_owned(), "deafened=false".to_owned()]),
        "{controls:?}"
    );

    h.set_voice_deafened(true);
    until("deafen sent", || {
        self_frames(&server).contains(&"deafened=true".to_owned())
    })
    .await;
    voice.on_signal(sid, VoiceSignal::State(moderated(false, true, true, true)));
    voice.on_signal(
        sid,
        VoiceSignal::State(moderated(false, false, false, false)),
    );
    assert_eq!(
        controls_of(&engine, owner)
            .into_iter()
            .rfind(|c| c.starts_with("deafened=")),
        Some("deafened=true".to_owned()),
        "the user's own deafen holds"
    );
    until("restated", || {
        self_frames(&server)
            .iter()
            .filter(|f| *f == "deafened=true")
            .count()
            == 2
    })
    .await;
    h.shutdown().await;
}

/// Frames the budget held back in one call never go out for the next:
/// after a move, the new call's own state is compared afresh (here its
/// fresh row already matches), and after a leave nothing goes out.
#[tokio::test(start_paused = true)]
async fn held_back_frames_follow_the_current_call_only() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.set_voice_muted(true);
    h.set_voice_muted(false);
    h.set_voice_muted(true);
    h.join_voice(sid, ch(11)).unwrap();
    h.set_voice_muted(false);
    until(
        "held in 11",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(11)),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        self_frames(&server),
        ["muted=true", "muted=false"],
        "the held mute was the old call's"
    );

    // Held back again, then left: nothing more.
    tokio::time::sleep(Duration::from_secs(2)).await;
    h.set_voice_deafened(true);
    h.set_voice_deafened(false);
    h.set_voice_deafened(true);
    h.leave_voice(sid);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        self_frames(&server)[2..],
        ["deafened=true", "deafened=false"],
        "nothing after the leave"
    );
    h.shutdown().await;
}

/// A moderator's lift that reaches the orchestrator only in a resync
/// roster restates the user's own state, as one in a `voice_state` does.
#[tokio::test(start_paused = true)]
async fn a_moderator_lift_in_a_resync_restates_the_users_own_state() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let voice = h.voice();
    let resync = |row: VoiceStateRow| VoiceSignal::Resync {
        roster: vec![row],
        announces: Vec::new(),
        watching: Arc::default(),
        lost: false,
    };
    let count = |f: &str| self_frames(&server).iter().filter(|x| *x == f).count();
    h.set_voice_muted(true);
    h.set_voice_muted(false);
    until("told unmuted", || count("muted=false") == 1).await;
    voice.on_signal(sid, VoiceSignal::State(moderated(true, false, true, false)));
    voice.on_signal(sid, resync(moderated(true, false, false, false)));
    until("mute restated", || count("muted=false") == 2).await;

    h.set_voice_deafened(true);
    h.set_voice_deafened(false);
    until("told undeafened", || count("deafened=false") == 1).await;
    voice.on_signal(sid, VoiceSignal::State(moderated(true, true, true, true)));
    voice.on_signal(sid, resync(moderated(true, true, false, false)));
    until("deafen restated", || count("deafened=false") == 2).await;
    h.shutdown().await;
}
