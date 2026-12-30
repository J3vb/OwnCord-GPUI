//! What the voice notices say (UI-35, UI-59), over the sample session of the
//! view-model fixtures.

#![allow(
    clippy::unwrap_used,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::sync::Arc;
use std::time::Duration;

use gpui::{Entity, TestAppContext, px};
use owncord_app::voice::notices::show;
use owncord_app::window::main::opened;
use owncord_client::types::{
    CallEnd, CameraProblem, ChannelId, DeviceKind, DeviceReport, DeviceStatus, PeerSecurity,
    PeerTrust, ScreenShareProblem, SessionId, SharedSound, SoundShareProblem, UserId, VoiceError,
    VoiceNotice, WsErrorCode,
};
use owncord_ui::ToastKind;
use owncord_ui::toast::{Toasts, shown};
use owncord_viewmodel::{ViewModels, fixtures};

const LOUNGE: i64 = fixtures::LOUNGE;

fn session(n: u64) -> SessionId {
    SessionId::new(n).unwrap()
}

fn channel(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

fn open(cx: &mut TestAppContext) -> Entity<ViewModels> {
    cx.update(|cx| {
        owncord_ui::init(cx);
        let models = fixtures::models(cx);
        fixtures::load(&models, session(1), 5, cx);
        models
    })
}

/// The toast `notice` shows, if any. One of an earlier notice may still stand.
fn said(
    notice: &VoiceNotice,
    models: &Entity<ViewModels>,
    cx: &mut TestAppContext,
) -> Option<(ToastKind, String)> {
    cx.update(|cx| {
        owncord_ui::toast::clear(cx);
        let before = shown(cx).len();
        show(notice, models, cx);
        let new = shown(cx).split_off(before).pop();
        new.map(|t| (t.kind, t.message))
    })
}

fn moved(on: SessionId, to: i64, by: Option<i64>, afk: bool) -> VoiceNotice {
    VoiceNotice::Moved {
        session: on,
        to: channel(to),
        by: by.and_then(UserId::new),
        afk,
    }
}

#[gpui::test]
fn a_move_names_who_and_where(cx: &mut TestAppContext) {
    let models = open(cx);
    let here = session(1);
    for (notice, text) in [
        (
            moved(here, LOUNGE, Some(2), false),
            "fox moved you to Lounge",
        ),
        (moved(here, LOUNGE, None, false), "You were moved to Lounge"),
        (
            moved(here, LOUNGE, Some(999), false),
            "You were moved to Lounge",
        ),
        (
            moved(here, 999, None, false),
            "You were moved to another voice channel",
        ),
        (
            moved(here, LOUNGE, None, true),
            "Moved to Lounge because you were idle",
        ),
        (
            moved(here, 999, None, true),
            "Moved to the AFK channel because you were idle",
        ),
        // User 2 of another server is somebody else.
        (
            moved(session(2), LOUNGE, Some(2), false),
            "You were moved to another voice channel",
        ),
    ] {
        let got = said(&notice, &models, cx);
        assert_eq!(got, Some((ToastKind::Info, text.to_owned())), "{notice:?}");
    }
}

#[gpui::test]
fn a_refused_join_says_why_or_asks_for_the_password(cx: &mut TestAppContext) {
    let models = open(cx);
    let refused = |code| VoiceNotice::JoinRefused {
        session: session(1),
        channel: channel(LOUNGE),
        code,
    };
    for (code, text) in [
        (
            Some(WsErrorCode::ChannelFull),
            "That voice channel is full.",
        ),
        (
            Some(WsErrorCode::Forbidden),
            "You don't have permission to join that voice channel.",
        ),
        (
            Some(WsErrorCode::TimedOut),
            "You're timed out and can't join voice right now.",
        ),
        (
            Some(WsErrorCode::NewMemberWait),
            "New members can't join voice yet.",
        ),
        (
            Some(WsErrorCode::VoiceError),
            "Voice is not available on this server right now.",
        ),
        (
            Some(WsErrorCode::BadRequest),
            "This voice channel was deleted or archived.",
        ),
        (
            Some(WsErrorCode::Internal),
            "Couldn't join voice. Try again.",
        ),
        (
            None,
            "Couldn't join voice. The server did not answer. Try again.",
        ),
    ] {
        let got = said(&refused(code), &models, cx);
        assert_eq!(got, Some((ToastKind::Error, text.to_owned())), "{code:?}");
    }
    let ask = |cx: &mut TestAppContext| {
        cx.update(|cx| models.read(cx).voice.read(cx).password_ask().is_some())
    };
    assert!(!ask(cx));
    let locked = refused(Some(WsErrorCode::PasswordRequired));
    assert_eq!(said(&locked, &models, cx), None, "the dialog says it");
    assert!(ask(cx));
}

#[gpui::test]
fn an_ended_call_and_a_lost_device_are_said(cx: &mut TestAppContext) {
    use ToastKind::{Error, Info};
    let models = open(cx);
    let ended = |end| VoiceNotice::Disconnected {
        session: session(1),
        channel: channel(LOUNGE),
        end,
    };
    let failed = |error, was_connected| VoiceNotice::Failed {
        session: session(1),
        channel: channel(LOUNGE),
        error,
        was_connected,
    };
    let device = |kind, status| VoiceNotice::Device(DeviceReport { kind, status });
    for (notice, want) in [
        (
            ended(CallEnd::Unsaid),
            Some((Error, "You were disconnected from voice.")),
        ),
        (
            ended(CallEnd::Moderator),
            Some((Error, "You were disconnected from voice by a moderator.")),
        ),
        (
            ended(CallEnd::ChannelGone),
            Some((Error, "This voice channel was deleted or archived.")),
        ),
        (
            ended(CallEnd::Refused(WsErrorCode::Forbidden)),
            Some((
                Error,
                "You no longer have permission to be in that voice channel.",
            )),
        ),
        (
            ended(CallEnd::Refused(WsErrorCode::ChannelFull)),
            Some((
                Error,
                "You were disconnected from voice, and the channel is full now.",
            )),
        ),
        (
            ended(CallEnd::Refused(WsErrorCode::PasswordRequired)),
            Some((
                Error,
                "You were disconnected from voice. The channel asks for a password now: join it again.",
            )),
        ),
        (
            ended(CallEnd::Refused(WsErrorCode::NotFound)),
            Some((Error, "This voice channel was deleted or archived.")),
        ),
        (
            ended(CallEnd::Refused(WsErrorCode::Internal)),
            Some((Error, "You were disconnected from voice.")),
        ),
        (
            ended(CallEnd::OtherDevice),
            Some((Info, "Your call moved to another device.")),
        ),
        (
            VoiceNotice::EndedWhileAway {
                session: session(1),
                channel: channel(LOUNGE),
            },
            Some((
                Info,
                "You left the voice channel because you were offline for more than 5 minutes.",
            )),
        ),
        (
            failed(VoiceError::Connect, false),
            Some((
                Error,
                "Couldn't join voice. Check your connection and try again.",
            )),
        ),
        (
            failed(VoiceError::Connect, true),
            Some((Error, "Couldn't reconnect to the call. Join again.")),
        ),
        (failed(VoiceError::Superseded, true), None),
        (
            device(DeviceKind::AudioInput, DeviceStatus::Switched),
            Some((
                Info,
                "Your microphone was disconnected. The default one is used now.",
            )),
        ),
        (
            device(DeviceKind::AudioInput, DeviceStatus::Missing),
            Some((Error, "No microphone was found.")),
        ),
        (
            device(DeviceKind::AudioInput, DeviceStatus::Refused),
            Some((
                Error,
                "OwnCord may not use the microphone. Allow it in your system settings and try again.",
            )),
        ),
        (device(DeviceKind::AudioOutput, DeviceStatus::Working), None),
    ] {
        let want = want.map(|(kind, text)| (kind, text.to_owned()));
        assert_eq!(said(&notice, &models, cx), want, "{notice:?}");
    }
}

/// A key not seen before is said with the username, not the nickname.
#[gpui::test]
fn a_new_key_names_the_person_by_their_username(cx: &mut TestAppContext) {
    let models = open(cx);
    let notice = |user| VoiceNotice::PeerKeyChanged {
        session: session(1),
        user: UserId::new(user).unwrap(),
    };
    let username = cx.update(|cx| {
        let user = UserId::new(2).unwrap();
        models.read(cx).username(session(1), user, cx).unwrap()
    });
    let (kind, text) = said(&notice(2), &models, cx).unwrap();
    assert_eq!(kind, ToastKind::Warning);
    assert!(text.starts_with(&format!("{username} is using a key")));
    let (_, text) = said(&notice(999), &models, cx).unwrap();
    assert!(!text.contains("{name}"), "{text}");
}

/// A key that is not trusted names the person too, and what can be done.
#[gpui::test]
fn a_key_that_is_not_trusted_says_what_it_stops(cx: &mut TestAppContext) {
    let models = open(cx);
    let username = cx.update(|cx| {
        let user = UserId::new(2).unwrap();
        models.read(cx).username(session(1), user, cx).unwrap()
    });
    let peer = |trust| PeerSecurity {
        user: UserId::new(2).unwrap(),
        trust,
        safety_number: Some(Arc::from("SIX")),
        key: Some(Arc::from("SIX")),
    };
    let failed = |trust| VoiceNotice::Failed {
        session: session(1),
        channel: channel(LOUNGE),
        error: VoiceError::HolderRefused(peer(trust)),
        was_connected: false,
    };
    let blocked = VoiceNotice::PeerBlocked {
        session: session(1),
        peer: peer(PeerTrust::Blocked),
    };
    for (notice, kind, part) in [
        (blocked, ToastKind::Warning, "uses a new key"),
        (
            failed(PeerTrust::Blocked),
            ToastKind::Error,
            "haven't trusted",
        ),
        (
            failed(PeerTrust::Unverified),
            ToastKind::Error,
            "missing or damaged",
        ),
        (
            failed(PeerTrust::StoreFailed),
            ToastKind::Error,
            "saved keys can't be read",
        ),
    ] {
        let (is, text) = said(&notice, &models, cx).unwrap();
        assert_eq!(is, kind, "{text}");
        assert!(text.contains(part) && text.contains(&*username), "{text}");
    }
}

#[gpui::test]
fn a_camera_that_went_off_says_why(cx: &mut TestAppContext) {
    let models = open(cx);
    let refused = |code| VoiceNotice::CameraRefused {
        session: session(1),
        channel: channel(LOUNGE),
        code,
    };
    for (notice, text) in [
        (
            VoiceNotice::Camera(CameraProblem::Stopped),
            "The camera was unplugged or stopped.",
        ),
        (
            VoiceNotice::Camera(CameraProblem::NotAllowed),
            "You don't have permission to use video here.",
        ),
        (
            refused(Some(WsErrorCode::VideoLimit)),
            "This channel has reached its video limit.",
        ),
        (
            refused(Some(WsErrorCode::TimedOut)),
            "You're timed out and can't turn on your camera right now.",
        ),
        (
            refused(Some(WsErrorCode::NewMemberWait)),
            "New members can't turn on their camera yet.",
        ),
        (
            refused(Some(WsErrorCode::VoiceError)),
            "Voice is not available on this server right now.",
        ),
        (refused(None), "The server did not turn your camera on."),
    ] {
        let got = said(&notice, &models, cx);
        assert_eq!(got, Some((ToastKind::Error, text.to_owned())), "{notice:?}");
    }
    let text = "Couldn't use that camera. Still using the previous one.".to_owned();
    let kept = said(&VoiceNotice::CameraKept, &models, cx);
    assert_eq!(kept, Some((ToastKind::Warning, text)));
}

#[gpui::test]
fn a_shared_screen_that_stopped_says_why(cx: &mut TestAppContext) {
    let models = open(cx);
    let refused = |code| VoiceNotice::ScreenShareRefused {
        session: session(1),
        channel: channel(LOUNGE),
        code,
    };
    for (notice, text) in [
        (
            VoiceNotice::ScreenShare(ScreenShareProblem::Gone),
            "What you shared was closed.",
        ),
        (
            VoiceNotice::ScreenShare(ScreenShareProblem::Failed),
            "Couldn't start screen sharing. Try again.",
        ),
        (
            VoiceNotice::ScreenShare(ScreenShareProblem::Stopped),
            "Your screen share stopped.",
        ),
        (
            refused(Some(WsErrorCode::Forbidden)),
            "You don't have permission to share your screen here.",
        ),
        (
            refused(Some(WsErrorCode::TimedOut)),
            "You're timed out and can't share your screen right now.",
        ),
        (
            refused(Some(WsErrorCode::NewMemberWait)),
            "New members can't share their screen yet.",
        ),
        (
            refused(Some(WsErrorCode::VoiceError)),
            "Voice is not available on this server right now.",
        ),
        (refused(None), "The server did not start your screen share."),
        (
            VoiceNotice::SoundShare(SharedSound::Music, SoundShareProblem::AppGone),
            "That app is no longer playing sound. Pick it again.",
        ),
        (
            VoiceNotice::SoundShare(SharedSound::Music, SoundShareProblem::Failed),
            "Couldn't share this app's sound. Try again, or pick another app.",
        ),
    ] {
        let got = said(&notice, &models, cx);
        assert_eq!(got, Some((ToastKind::Error, text.to_owned())), "{notice:?}");
    }
    // The picture goes on without its sound.
    let quiet = VoiceNotice::SoundShare(SharedSound::Stream, SoundShareProblem::Failed);
    let text = "Couldn't share this sound. The picture is still shared.".to_owned();
    assert_eq!(said(&quiet, &models, cx), Some((ToastKind::Warning, text)));
    let lost = said(&VoiceNotice::ScreenShareLost, &models, cx);
    assert_eq!(lost, None, "its call is over");
    cx.update(|cx| fixtures::call(&models, session(1), Duration::ZERO, cx));
    let lost = said(&VoiceNotice::ScreenShareLost, &models, cx);
    let text = "Your screen share stopped when the connection dropped".to_owned();
    assert_eq!(lost, Some((ToastKind::Warning, text)));
    let kept = said(&VoiceNotice::ScreenShareKept, &models, cx);
    let text = "Couldn't change what you're sharing.".to_owned();
    assert_eq!(kept, Some((ToastKind::Warning, text)));
    // Its window goes too, and that is said.
    let gone = VoiceNotice::SoundShare(SharedSound::Stream, SoundShareProblem::AppGone);
    assert_eq!(said(&gone, &models, cx), None);
}

/// Trouble with a device is taken back once it works again, in both windows;
/// what is said about the other device stays.
#[gpui::test]
fn what_is_said_about_a_device_goes_when_it_works_again(cx: &mut TestAppContext) {
    let models = open(cx);
    let tell = |kind, status, cx: &mut TestAppContext| {
        let notice = VoiceNotice::Device(DeviceReport { kind, status });
        cx.update(|cx| show(&notice, &models, cx));
    };
    let messages = |shown: Vec<owncord_ui::toast::Shown>| -> Vec<String> {
        shown.into_iter().map(|t| t.message).collect()
    };
    let speakers = "Couldn't open the speakers. Pick others in Settings > Voice & video.";
    for trouble in [
        DeviceStatus::Failed,
        DeviceStatus::Missing,
        DeviceStatus::Refused,
    ] {
        tell(DeviceKind::AudioOutput, DeviceStatus::Failed, cx);
        tell(DeviceKind::AudioInput, trouble, cx);
        assert_eq!(cx.update(|cx| shown(cx)).len(), 2);
        tell(DeviceKind::AudioInput, DeviceStatus::Working, cx);
        assert_eq!(messages(cx.update(|cx| shown(cx))), [speakers]);
    }
    tell(DeviceKind::AudioInput, DeviceStatus::Failed, cx);
    tell(DeviceKind::AudioInput, DeviceStatus::Switched, cx);
    let switched = "Your microphone was disconnected. The default one is used now.";
    assert_eq!(messages(cx.update(|cx| shown(cx))), [speakers, switched]);

    let call = cx.update(|cx| Toasts::of_call(px(0.), cx));
    tell(DeviceKind::AudioInput, DeviceStatus::Failed, cx);
    assert_eq!(call.read_with(cx, |t, _| t.shown().len()), 1);
    tell(DeviceKind::AudioInput, DeviceStatus::Working, cx);
    tell(DeviceKind::AudioOutput, DeviceStatus::Working, cx);
    assert_eq!(call.read_with(cx, |t, _| t.shown().len()), 0);
    assert_eq!(messages(cx.update(|cx| shown(cx))), [switched]);
}

/// What concerns a call that goes on is said in the call's own window; a join
/// that was refused and the end of the call, which closes that window, are
/// said in the main one.
#[gpui::test]
fn a_call_in_its_own_window_says_there_what_concerns_it(cx: &mut TestAppContext) {
    let models = open(cx);
    let (session, channel) = (session(1), channel(LOUNGE));
    cx.update(|cx| fixtures::call(&models, session, Duration::ZERO, cx));
    let device = DeviceReport {
        kind: DeviceKind::AudioInput,
        status: DeviceStatus::Missing,
    };
    let code = None;
    let user = UserId::new(2).unwrap();
    let here = [
        moved(session, LOUNGE, Some(2), false),
        VoiceNotice::Device(device),
        VoiceNotice::MicrophoneNotSent,
        VoiceNotice::PeerKeyChanged { session, user },
        VoiceNotice::Camera(CameraProblem::Stopped),
        VoiceNotice::CameraKept,
        VoiceNotice::CameraRefused {
            session,
            channel,
            code,
        },
        VoiceNotice::ScreenShare(ScreenShareProblem::Gone),
        VoiceNotice::ScreenShareLost,
        VoiceNotice::ScreenShareKept,
        VoiceNotice::ScreenShareRefused {
            session,
            channel,
            code,
        },
        VoiceNotice::SoundShare(SharedSound::Music, SoundShareProblem::AppGone),
        VoiceNotice::SoundShare(SharedSound::Stream, SoundShareProblem::Failed),
    ];
    // How much `notice` says in the call's window and in the main one.
    let counts = |notice: &VoiceNotice, cx: &mut TestAppContext| {
        let call = cx.update(|cx| Toasts::of_call(px(0.), cx));
        let main = usize::from(said(notice, &models, cx).is_some());
        (call.read_with(cx, |t, _| t.shown().len()), main)
    };
    for notice in &here {
        assert_eq!(counts(notice, cx), (1, 0), "{notice:?}");
    }
    for notice in [
        VoiceNotice::JoinRefused {
            session,
            channel,
            code,
        },
        VoiceNotice::Disconnected {
            session,
            channel,
            end: CallEnd::Unsaid,
        },
        VoiceNotice::EndedWhileAway { session, channel },
        VoiceNotice::Failed {
            session,
            channel,
            error: VoiceError::Connect,
            was_connected: true,
        },
    ] {
        assert_eq!(counts(&notice, cx), (0, 1), "{notice:?}");
    }

    // The user is in the main window: its panel has the same buttons.
    let main = cx.add_window(|_, _| gpui::Empty);
    main.update(cx, |_, window, cx| {
        window.activate_window();
        opened(Some(window.window_handle()), cx);
    })
    .unwrap();
    cx.run_until_parked();
    for notice in &here {
        assert_eq!(counts(notice, cx), (0, 1), "{notice:?}");
    }
}
