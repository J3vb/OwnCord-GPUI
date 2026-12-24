//! Says once what happened to a call: a refused join, a call the server
//! ended or moved, trouble with a device and a voice room that is nearly
//! full, as toasts (UI-35). The texts are the current client's (J3vb/OwnCord
//! `Client/src/i18n/connect.ts` and `Client/src/i18n/voice.ts`, AGPL-3.0).

use std::time::Duration;

use feat_voice_ui::music::problem_text as music_problem;
use feat_voice_ui::preview::problem_text;
use feat_voice_ui::share::problem_text as share_problem;
use gpui::{App, Entity};
use owncord_client::ClientHandle;
use owncord_client::types::{
    ChannelId, DeviceKind, DeviceReport, DeviceStatus, SessionId, SharedSound, UserId, VoiceError,
    VoiceNotice, VoiceRoomWarning, WsErrorCode,
};
use owncord_ui::errors::refusal;
use owncord_ui::{Key, Text, Toast, ToastKind, UserText};
use owncord_viewmodel::ViewModels;

/// How long the warning about a nearly full room shows: it asks for a
/// decision.
const ROOM_WARNING_TIME: Duration = Duration::from_secs(15);

/// Shows the client's voice notices until it stops.
pub(crate) fn follow(client: &ClientHandle, models: &Entity<ViewModels>, cx: &mut App) {
    let Some(mut notices) = client.take_voice_notices() else {
        return;
    };
    let models = models.downgrade();
    cx.spawn(async move |cx| {
        while let Some(notice) = notices.recv().await {
            let Some(models) = models.upgrade() else {
                return;
            };
            cx.update(|cx| show(&notice, &models, cx));
        }
    })
    .detach();
}

/// Says `notice`: in the password dialog when that waits for it, else as a
/// toast.
pub fn show(notice: &VoiceNotice, models: &Entity<ViewModels>, cx: &mut App) {
    if let VoiceNotice::JoinRefused {
        session,
        channel,
        code,
    } = notice
    {
        let voice = models.read(cx).voice.clone();
        let in_dialog = voice.update(cx, |v, cx| {
            cx.notify();
            v.join_refused(*session, *channel, *code)
        });
        if in_dialog {
            return;
        }
    }
    if let VoiceNotice::PeerKeyChanged { session, user } = notice {
        let name = models.read(cx).username(*session, *user, cx).map_or_else(
            || Text::new(Key::VoiceUnknownMember).resolve(),
            |n| UserText::new(n.to_string()).0,
        );
        // It stays until it is closed: the user may be away from the PC.
        Toast::new(
            ToastKind::Warning,
            Text::new(Key::VoicePeerKeyChanged).arg("name", name),
        )
        .sticky()
        .show(cx);
        return;
    }
    if let Some((kind, text)) = message(notice, models, cx) {
        let toast = Toast::new(kind, text);
        let main = crate::window::main::main_window(cx);
        // A call that goes on says it in its own window, unless the user is
        // in the main one: the camera and the share have buttons there too.
        if goes_on(notice) && (main.is_none() || cx.active_window() != main) {
            toast.show_in_call(cx);
        } else {
            toast.show(cx);
        }
    }
}

/// Whether `notice` is about what the user sends or hears in a call that goes
/// on.
fn goes_on(notice: &VoiceNotice) -> bool {
    matches!(
        notice,
        VoiceNotice::Device(_)
            | VoiceNotice::MicrophoneNotSent
            | VoiceNotice::Camera(_)
            | VoiceNotice::CameraRefused { .. }
            | VoiceNotice::ScreenShare(_)
            | VoiceNotice::ScreenShareRefused { .. }
            | VoiceNotice::SoundShare(..)
    )
}

fn message(
    notice: &VoiceNotice,
    models: &Entity<ViewModels>,
    cx: &App,
) -> Option<(ToastKind, Text)> {
    use ToastKind::{Error, Info, Warning};
    Some(match notice {
        VoiceNotice::JoinRefused { code, .. } => {
            let key = match code {
                None => Key::VoiceJoinNoAnswer,
                Some(_) => refusal(
                    *code,
                    &[
                        (WsErrorCode::ChannelFull, Key::VoiceChannelFull),
                        (WsErrorCode::Forbidden, Key::VoiceJoinForbidden),
                    ],
                    Key::VoiceJoinRefused,
                ),
            };
            (Error, Text::new(key))
        }
        VoiceNotice::Disconnected {
            moved_to_other_device: true,
            ..
        }
        | VoiceNotice::Failed {
            error: VoiceError::HeldElsewhere,
            ..
        } => (Info, Text::new(Key::VoiceElsewhere)),
        VoiceNotice::Disconnected { .. } => (Error, Text::new(Key::VoiceKicked)),
        VoiceNotice::Failed {
            error,
            was_connected,
            ..
        } => {
            let key = match error {
                VoiceError::Superseded => return None,
                VoiceError::Connect if *was_connected => Key::VoiceLost,
                VoiceError::Connect => Key::VoiceJoinFailed,
                VoiceError::E2ee(_) => Key::VoiceNotSecured,
                _ => Key::VoiceDisconnected,
            };
            (Error, Text::new(key))
        }
        VoiceNotice::Moved {
            session,
            to,
            by,
            afk,
        } => (Info, moved(*session, *to, *by, *afk, models, cx)),
        VoiceNotice::Device(report) => device(*report)?,
        VoiceNotice::MicrophoneNotSent => (Warning, Text::new(Key::VoiceMicNotSent)),
        VoiceNotice::Camera(problem) => (Error, problem_text(*problem)),
        VoiceNotice::CameraRefused { code, .. } => {
            let key = match code {
                Some(WsErrorCode::VideoLimit) => Key::CameraLimit,
                Some(WsErrorCode::Forbidden) => Key::CameraNotAllowed,
                _ => Key::CameraRefused,
            };
            (Error, Text::new(key))
        }
        VoiceNotice::ScreenShare(problem) => (Error, share_problem(*problem)),
        VoiceNotice::SoundShare(SharedSound::Stream, _) => {
            (Warning, Text::new(Key::ShareSoundFailed))
        }
        VoiceNotice::SoundShare(SharedSound::Music, problem) => (Error, music_problem(*problem)),
        VoiceNotice::ScreenShareRefused { code, .. } => {
            let key = match code {
                Some(WsErrorCode::VideoLimit) => Key::CameraLimit,
                Some(WsErrorCode::Forbidden) => Key::ShareNotAllowed,
                _ => Key::ShareRefused,
            };
            (Error, Text::new(key))
        }
        _ => return None,
    })
}

fn moved(
    session: SessionId,
    to: ChannelId,
    by: Option<UserId>,
    afk: bool,
    models: &Entity<ViewModels>,
    cx: &App,
) -> Text {
    let m = models.read(cx);
    let unnamed = if afk {
        Key::VoiceAfkUnnamed
    } else {
        Key::VoiceChannelUnnamed
    };
    let channel = m.voice.read(cx).name_of(session, to).map_or_else(
        || Text::new(unnamed).resolve().to_string(),
        |n| n.to_string(),
    );
    if afk {
        return Text::new(Key::VoiceMovedAfk).arg("channel", channel);
    }
    let by = m
        .members_of(session, cx)
        .zip(by)
        .and_then(|(list, user)| list.members().iter().find(|x| x.user == user))
        .filter(|x| !x.name.is_empty());
    match by {
        Some(by) => Text::new(Key::VoiceMovedBy)
            .arg("name", by.name.to_string())
            .arg("channel", channel),
        None => Text::new(Key::VoiceMoved).arg("channel", channel),
    }
}

/// `None` for what needs no words.
fn device(report: DeviceReport) -> Option<(ToastKind, Text)> {
    let input = match report.kind {
        DeviceKind::AudioInput => true,
        DeviceKind::AudioOutput => false,
        DeviceKind::Camera => return None,
    };
    let (kind, key) = match (report.status, input) {
        (DeviceStatus::Switched, true) => (ToastKind::Info, Key::VoiceInputSwitched),
        (DeviceStatus::Switched, false) => (ToastKind::Info, Key::VoiceOutputSwitched),
        (DeviceStatus::Missing, true) => (ToastKind::Error, Key::VoiceNoInput),
        (DeviceStatus::Missing, false) => (ToastKind::Error, Key::VoiceNoOutput),
        (DeviceStatus::Failed, true) => (ToastKind::Error, Key::VoiceInputFailed),
        (DeviceStatus::Failed, false) => (ToastKind::Error, Key::VoiceOutputFailed),
        _ => return None,
    };
    Some((kind, Text::new(key)))
}

/// Warns an administrator that a voice room is nearly full, or larger than
/// what was tested.
pub(crate) fn room_warning(
    session: SessionId,
    warning: &VoiceRoomWarning,
    models: &Entity<ViewModels>,
    cx: &mut App,
) {
    let name = models
        .read(cx)
        .voice
        .read(cx)
        .name_of(session, warning.channel_id)
        .map_or_else(
            || Text::new(Key::VoiceRoomUnnamed).resolve(),
            |n| UserText::new(n.to_string()).0,
        );
    let (key, bound, count) = if warning.limit > 0 {
        (Key::VoiceRoomNearLimit, "limit", warning.limit)
    } else {
        (Key::VoiceRoomNoLimit, "measured", warning.measured)
    };
    let text = Text::new(key)
        .arg("name", name)
        .arg("users", warning.users.to_string())
        .arg(bound, count.to_string());
    Toast::new(ToastKind::Warning, text)
        .lasting(ROOM_WARNING_TIME)
        .show(cx);
}
