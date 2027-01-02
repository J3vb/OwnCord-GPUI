//! Calls: joining and ringing, the user's own microphone and camera, what is
//! shared and heard, and the keys people are known by.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{App, KeyDownEvent, Keystroke, TestAppContext};
use owncord_app::window::main::reopen_with;
use owncord_client::KeyChange;
use owncord_client::test_support::{VoiceDirective, VoiceOutput, VoiceOutputKind};
use owncord_client::types::{
    CallAction, CallStatus, EngineState, PictureSize, ScreenShare, ScreenShareProblem,
    ScreenSource, SessionId, ShareMode, ShareQuality, SharedSound, SoundAppId, SoundShareProblem,
    SoundSource, SoundTarget,
};
use owncord_testserver::FakeServer;
use owncord_viewmodel::VoiceControl;
use serde_json::json;

use crate::rig::{ME, Rig, ch, uid};

/// A voice channel of the fake server.
const VOICE: i64 = 10;

impl Rig {
    /// Joins the voice channel; its call is held after this.
    fn in_call(&self) {
        (self.cx).update(|cx| self.chat.join_voice(self.here, ch(VOICE), cx));
        self.held();
    }

    /// The call is held, and the server listed the user in it: nobody is
    /// rung before that.
    pub fn held(&self) {
        let status = self.client.call_status();
        let listed = |cx: &App| self.models.read(cx).voice_row(self.here, uid(ME)).is_some();
        self.wait("the call", || {
            matches!(&*status.borrow(), CallStatus::Held { .. }) && self.cx.read(listed)
        });
    }

    /// The media of the held call connected.
    fn media_connects(&self) {
        let status = self.client.call_status().borrow().clone();
        let CallStatus::Held { owner, .. } = status else {
            panic!("no call is held");
        };
        let kind = VoiceOutputKind::State(EngineState::Connected { secured: true });
        let engine = self.engine.clone();
        self.on_client(async move { engine.emit(VoiceOutput { owner, kind }).await })
            .unwrap();
    }
}

/// A DM with a user who is there to answer.
fn with_dm(server: &FakeServer) {
    server.add_account("alice", 2, "alice");
    server.add_dm(2, 0);
}

/// The channel of the first DM the fake server opens.
const DM: i64 = 1_000;

#[gpui::test]
fn a_call_is_joined_and_left(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |s| {
        s.script(|s| s.voice_passwords = vec![(VOICE, "open sesame")]);
    });
    let (chat, here) = (&rig.chat, rig.here);
    let room = json!({"channel_id": VOICE});
    rig.sends("voice_join", &room, |cx| {
        chat.join_voice(here, ch(VOICE), cx);
    });
    let status = rig.client.call_status();
    rig.wait("the refusal", || {
        matches!(&*status.borrow(), CallStatus::Idle)
    });
    let word = json!({"channel_id": VOICE, "password": "open sesame"});
    rig.sends("voice_join", &word, |cx| {
        assert!(chat.join_voice_with_password(here, ch(VOICE), "open sesame".into(), cx));
    });
    rig.held();
    rig.sends("voice_leave", &json!({}), |cx| chat.leave_voice(here, cx));
}

#[gpui::test]
fn a_join_is_taken_back_before_its_answer(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |s| s.script(|s| s.swallow_joins = true));
    let (chat, here) = (&rig.chat, rig.here);
    rig.sends("voice_join", &json!({"channel_id": VOICE}), |cx| {
        chat.join_voice(here, ch(VOICE), cx);
    });
    rig.sends("voice_leave", &json!({}), |cx| {
        chat.cancel_voice_join(here, ch(VOICE), cx);
    });
    let status = rig.client.call_status();
    rig.wait("no join", || matches!(&*status.borrow(), CallStatus::Idle));
}

#[gpui::test]
fn a_started_call_rings_once_it_is_connected(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, with_dm);
    let (chat, here) = (&rig.chat, rig.here);
    let dm = json!({"channel_id": DM});
    rig.sends("voice_join", &dm, |cx| chat.start_call(here, ch(DM), cx));
    rig.held();
    assert!(rig.server.client_frames("call_ring").is_empty());
    rig.sends("call_ring", &dm, |_| rig.media_connects());
}

#[gpui::test]
fn a_ringing_call_is_answered_or_declined(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, with_dm);
    let (chat, here) = (&rig.chat, rig.here);
    let dm = json!({"channel_id": DM});
    rig.sends("call_decline", &dm, |cx| {
        chat.decline_call(here, ch(DM), cx);
    });
    rig.sends("voice_join", &dm, |cx| chat.answer_call(here, ch(DM), cx));
    rig.held();
    rig.sends("call_ring", &dm, |cx| chat.ring_call(here, ch(DM), cx));
}

/// A call with video is joined first; the camera goes on in it (D-642).
#[gpui::test]
fn a_call_with_video_turns_the_camera_on(cx: &mut TestAppContext) {
    type Call = fn(&dyn feat_chat::ChatActions, SessionId, &mut App);
    let calls: [Call; 2] = [
        |chat, here, cx| chat.start_video_call(here, ch(DM), cx),
        |chat, here, cx| chat.answer_call_with_video(here, ch(DM), cx),
    ];
    for call in calls {
        let rig = Rig::new(cx, with_dm);
        let (chat, here) = (&rig.chat, rig.here);
        let dm = json!({"channel_id": DM});
        rig.sends("voice_join", &dm, |cx| call(&**chat, here, cx));
        rig.held();
        let on = |d: &VoiceDirective| matches!(d, VoiceDirective::SetCamera { on: true, .. });
        rig.wait("the camera", || rig.engine.directives().iter().any(on));
    }
}

#[gpui::test]
fn a_microphone_that_failed_is_asked_for_again(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let chat = &rig.chat;
    rig.directs(
        "the microphone",
        |cx| chat.retry_microphone(cx),
        |d| matches!(d, VoiceDirective::RetryMicrophone),
    );
}

/// The user's microphone, ears and camera, by button and by key.
#[gpui::test]
fn the_users_own_switches_reach_the_engine(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let (chat, call, here) = (&rig.chat, &rig.call, rig.here);
    rig.in_call();
    let muted = |on| move |d: &VoiceDirective| matches!(d, VoiceDirective::SetMuted { muted, .. } if *muted == on);
    let deafened = |on| move |d: &VoiceDirective| matches!(d, VoiceDirective::SetDeafened { deafened, .. } if *deafened == on);
    rig.directs(
        "a mute",
        |cx| chat.set_voice_control(VoiceControl::Mute(true), cx),
        muted(true),
    );
    rig.directs(
        "its end",
        |cx| call.set_voice_control(VoiceControl::Mute(false), cx),
        muted(false),
    );
    rig.directs(
        "a deafen",
        |cx| chat.set_voice_control(VoiceControl::Deafen(true), cx),
        deafened(true),
    );
    rig.directs(
        "its end",
        |cx| call.set_voice_control(VoiceControl::Deafen(false), cx),
        deafened(false),
    );

    let _keys = (rig.cx)
        .update(|cx| owncord_app::voice::shortcuts::start(rig.client.clone(), &rig.models, cx));
    let press = KeyDownEvent {
        keystroke: Keystroke::parse("ctrl-shift-m").unwrap(),
        is_held: false,
        prefer_character_input: false,
    };
    rig.directs(
        "a mute by key",
        |cx| assert!(call.key_down(&press, cx)),
        muted(true),
    );
    rig.directs(
        "its end once the key went up",
        |cx| {
            call.key_up(Some("m"), cx);
            assert!(call.key_down(&press, cx));
        },
        muted(false),
    );

    rig.directs(
        "the camera",
        |cx| call.set_camera(true, cx),
        |d| matches!(d, VoiceDirective::SetCamera { on: true, .. }),
    );
    rig.sends("voice_leave", &json!({}), |cx| call.leave(here, cx));
}

/// What the user shares, whom they watch and how loud they hear them.
#[gpui::test]
fn what_is_shared_and_heard_reaches_the_engine(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let (chat, call, here) = (&rig.chat, &rig.call, rig.here);
    rig.in_call();
    rig.media_connects();
    let share = ScreenShare {
        source: ScreenSource::Screen { monitor: 4 },
        quality: ShareQuality::Medium,
        mode: ShareMode::default(),
        fps: 30,
        cursor: true,
        copy: false,
        test: None,
    };
    rig.directs(
        "the screen",
        |cx| call.share_screen(Some(share), false, cx),
        |d| matches!(d, VoiceDirective::ShareScreen { share: Some(s), .. } if *s == share),
    );
    let player = SoundAppId {
        process: 9,
        program: "player".into(),
    };
    let target = SoundTarget::App(player.clone());
    rig.directs(
        "the music",
        |cx| call.share_music(Some(player.clone()), cx),
        |d| {
            matches!(d, VoiceDirective::ShareSound { sound: SharedSound::Music, target: Some(t), .. }
                if *t == target)
        },
    );
    rig.sends("voice_watch", &json!({"user_ids": [2, 3]}), |cx| {
        call.set_watching(vec![uid(2), uid(3)], cx);
    });
    rig.sends(
        "voice_watch",
        &json!({"user_ids": [2, 3], "music_id": 3}),
        |cx| call.listen_to_music(Some(uid(3)), cx),
    );
    let music = SoundSource {
        user: uid(3),
        sound: SharedSound::Music,
    };
    rig.cx.update(|cx| {
        call.set_sound_volume(here, music, 40, cx);
        assert_eq!(call.sound_volume(here, music, cx), 40);
        let screen = SoundSource {
            sound: SharedSound::Stream,
            ..music
        };
        assert_eq!(call.sound_volume(here, screen, cx), 100);
        call.set_sound_muted(here, music, true, cx);
        assert_eq!(call.sound_volume(here, music, cx), 0);
        assert_eq!(call.sound_volume(here, screen, cx), 100);
        call.set_sound_muted(here, music, false, cx);
        assert_eq!(call.sound_volume(here, music, cx), 40);
    });

    let volume = |percent| {
        move |d: &VoiceDirective| {
            matches!(d, VoiceDirective::SetPeerVolume { user, volume, .. }
                if user.get() == 2 && volume.percent() == percent)
        }
    };
    let sound = || {
        rig.cx.update(|cx| {
            let s = chat.peer_sound(here, uid(2), cx);
            (s.volume.percent(), s.muted)
        })
    };
    rig.directs(
        "a volume",
        |cx| chat.set_peer_volume(here, uid(2), 150, cx),
        volume(150),
    );
    assert_eq!(sound(), (150, false));
    rig.directs(
        "a mute of somebody else",
        |cx| chat.set_peer_muted(here, uid(2), true, cx),
        volume(0),
    );
    assert_eq!(sound(), (150, true));
    rig.directs(
        "the end of the mute, from the call's own window",
        |cx| call.set_peer_muted(here, uid(2), false, cx),
        volume(150),
    );
    rig.directs(
        "a volume from there",
        |cx| call.set_peer_volume(here, uid(2), 60, cx),
        volume(60),
    );
    let heard = rig.cx.update(|cx| call.peer_sound(here, uid(2), cx));
    assert_eq!((heard.volume.percent(), heard.muted), (60, false));
}

/// What the call offers without a share: the fake engine has no screens.
#[gpui::test]
fn what_can_be_shared_is_the_engines_answer(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let call = &rig.call;
    let none = ScreenShareProblem::Unsupported;
    assert_eq!(rig.answer(|cx| call.shareable_screens(cx)), Err(none));
    let apps = rig.answer(|cx| call.sound_apps(cx));
    assert_eq!(apps, Err(SoundShareProblem::Unsupported));
    assert_eq!(rig.answer(|cx| call.cameras(cx)), []);
    assert!(call.desktop_picks(false).is_none() && !call.previews_show());
    assert!(call.can_share_screens());
    assert!(std::sync::Arc::ptr_eq(
        &call.store(),
        &rig.client.settings()
    ));
    let sources = vec![ScreenSource::Screen { monitor: 4 }];
    let size = PictureSize {
        width: 100,
        height: 100,
    };
    let own = call.videos().preview();
    own.show(Some(size));
    assert!(rig.client.video().stage().preview_wanted());
    let each = Box::new(|_, _, _: &mut _| panic!("a picture without a screen"));
    rig.answer(|cx| call.screen_previews(sources, size, each, cx));

    let opened = Rc::new(Cell::new(0));
    let count = Rc::clone(&opened);
    rig.cx.update(|cx| {
        reopen_with(Rc::new(move |_| count.set(count.get() + 1)), cx);
        call.show_main_window(cx);
        rig.people.show_main_window(cx);
    });
    assert_eq!(opened.get(), 2);
}

#[gpui::test]
fn a_moderator_acts_on_the_named_person(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let act = CallAction::Mute {
        channel: ch(VOICE),
        user: uid(2),
        muted: true,
    };
    rig.sends(
        "voice_mod_mute",
        &json!({"channel_id": VOICE, "user_id": 2, "muted": true}),
        |cx| rig.chat.voice_action(rig.here, act, cx),
    );
}

/// Two keys (points of the curve everybody knows): the first one can go once
/// the second is trusted, and the last one stays.
#[gpui::test]
fn a_persons_keys_are_trusted_and_forgotten(cx: &mut TestAppContext) {
    const OLD: &str =
        "BGsX0fLhLEJH+Lzm5WOkQPJ3A32BLeszoPShOUXYmMKWT+NC4v4af5uO5+tKfA+eFivOM1drMV7Oy7ZAaDe/UfU=";
    const NEW: &str =
        "BHzyexiNA09+ilI4AwS1GsPAiWnid/IbNaYLSPxHZpl4B3dVENuO0EApPZrGn3Qw27p9reY86YIpngS3nSJ4c9E=";
    let rig = Rig::new(cx, |_| {});
    let (chat, here) = (&rig.chat, rig.here);
    let keys = |user| {
        let keys = rig.cx.read(|cx| chat.trusted_keys(here, uid(user), cx));
        let keys = keys.unwrap().into_iter();
        keys.map(|k| k.key.to_string()).collect::<Vec<_>>()
    };
    for key in [OLD, NEW] {
        let saved = rig.answer(|cx| chat.confirm_key(here, uid(2), key, cx));
        assert_eq!(saved, KeyChange::Done);
    }
    assert_eq!(keys(2), [NEW, OLD]);
    assert!(keys(3).is_empty() && keys(ME).is_empty());
    let gone = rig.answer(|cx| chat.forget_key(here, uid(2), OLD, cx));
    assert_eq!((gone, keys(2)), (KeyChange::Done, vec![NEW.to_owned()]));
    let kept = rig.answer(|cx| chat.forget_key(here, uid(2), NEW, cx));
    assert_eq!(kept, KeyChange::Kept);
}
