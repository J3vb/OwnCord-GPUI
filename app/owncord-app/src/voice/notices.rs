//! Says once what happened to a call: a refused join, a call the server
//! ended or moved, trouble with a device and a voice room that is nearly
//! full, as toasts (UI-35). The texts are the current client's (J3vb/OwnCord
//! `Client/src/i18n/connect.ts` and `Client/src/i18n/voice.ts`, AGPL-3.0).

use std::time::Duration;

use feat_voice_ui::ShareAgain;
use feat_voice_ui::music::problem_text as music_problem;
use feat_voice_ui::preview::problem_text;
use feat_voice_ui::share::problem_text as share_problem;
use gpui::{App, Entity, Window};
use owncord_client::ClientHandle;
use owncord_client::types::{
    CallEnd, ChannelId, DeviceKind, DeviceReport, DeviceStatus, PeerTrust, SessionId, SharedSound,
    SoundShareProblem, UserId, VoiceError, VoiceNotice, VoiceRoomWarning, WsErrorCode,
};
use owncord_ui::errors::refusal;
use owncord_ui::toast::withdraw;
use owncord_ui::voice::person_name;
use owncord_ui::{Key, Text, Toast, ToastKind, UserText};
use owncord_viewmodel::{KeyReview, ViewModels};

use crate::desktop::notices::open_after_settings;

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
    if *notice == VoiceNotice::ScreenShareLost && models.read(cx).voice.read(cx).place().is_none() {
        // The call ended before this was shown.
        return;
    }
    if let VoiceNotice::Device(report) = notice
        && matches!(
            report.status,
            DeviceStatus::Working | DeviceStatus::Switched
        )
    {
        trouble_is_over(report.kind, cx);
    }
    if let Some((kind, text)) = message(notice, models, cx) {
        let mut toast = Toast::new(kind, text);
        if let Some(review) = key_to_review(notice) {
            let voice = models.read(cx).voice.downgrade();
            toast = toast.action(Text::new(Key::VoiceReviewKey), move |_, cx| {
                // The notice may stand in the call's window.
                crate::window::main::bring_forward(cx);
                let review = review.clone();
                let asked = voice.update(cx, |v, cx| {
                    v.review_key(review);
                    cx.notify();
                });
                drop(asked);
            });
        }
        if *notice == VoiceNotice::ScreenShareLost {
            let models = models.downgrade();
            toast = toast.action(Text::new(Key::ShareAgain), move |window, cx| {
                if let Some(models) = models.upgrade() {
                    share_again(&models, window, cx);
                }
            });
        }
        // It stays until it is closed or the device works again, also when a notification opens another
        // server: the user may be away, or the PC only just awake. Trouble
        // with a device is about this PC, not about a server.
        if matches!(
            (notice, kind),
            (VoiceNotice::Device(_), ToastKind::Error)
                | (
                    VoiceNotice::EndedWhileAway { .. }
                        | VoiceNotice::PeerKeyChanged { .. }
                        | VoiceNotice::PeerBlocked { .. }
                        | VoiceNotice::ScreenShareLost,
                    _
                )
        ) {
            toast = toast.sticky();
        }
        if goes_on(notice) {
            show_at_call(toast, cx);
        } else {
            toast.show(cx);
        }
    }
}

/// "Share again" in `window`: the settings would lie over the picker, so they
/// close first.
fn share_again(models: &Entity<ViewModels>, window: &Window, cx: &mut App) {
    let m = models.read(cx);
    if !m.voice.read(cx).held() {
        // The call is lost once more. The notice waits for it.
        let models = models.clone();
        cx.defer(move |cx| show(&VoiceNotice::ScreenShareLost, &models, cx));
        return;
    }
    let navigator = m.navigator.clone();
    let in_main = crate::window::main::main_window(cx) == Some(window.window_handle());
    if in_main && navigator.read(cx).settings().is_some() {
        open_after_settings(&navigator, |cx| cx.dispatch_action(&ShareAgain), cx);
    } else {
        cx.dispatch_action(&ShareAgain);
    }
}

/// Says something about a call that goes on in its own window, unless the user
/// is in the main one: the camera, the share and the microphone have buttons
/// there too.
pub(crate) fn show_at_call(toast: Toast, cx: &mut App) {
    let main = crate::window::main::main_window(cx);
    if main.is_some() && cx.active_window() == main {
        toast.show(cx);
    } else {
        toast.show_in_call(cx);
    }
}

/// Whether `notice` is about a call that goes on (D-517). No `_` here: a new
/// notice has to choose its window.
fn goes_on(notice: &VoiceNotice) -> bool {
    match notice {
        VoiceNotice::Moved { .. }
        | VoiceNotice::Device(_)
        | VoiceNotice::MicrophoneNotSent
        | VoiceNotice::PeerKeyChanged { .. }
        | VoiceNotice::PeerBlocked { .. }
        | VoiceNotice::Camera(_)
        | VoiceNotice::CameraKept
        | VoiceNotice::CameraRefused { .. }
        | VoiceNotice::ScreenShare(_)
        | VoiceNotice::ScreenShareLost
        | VoiceNotice::ScreenShareKept
        | VoiceNotice::ScreenShareRefused { .. }
        | VoiceNotice::SoundShare(..) => true,
        // A refused join is answered where it was asked for, and the end of a
        // call closes its window.
        VoiceNotice::JoinRefused { .. }
        | VoiceNotice::Disconnected { .. }
        | VoiceNotice::EndedWhileAway { .. }
        | VoiceNotice::Failed { .. } => false,
    }
}

fn message(
    notice: &VoiceNotice,
    models: &Entity<ViewModels>,
    cx: &App,
) -> Option<(ToastKind, Text)> {
    use ToastKind::{Error, Info, Warning};
    let named = |key, session: &SessionId, user| about(key, *session, user, models, cx);
    Some(match notice {
        VoiceNotice::JoinRefused { code, .. } => {
            let key = match code {
                None => Key::VoiceJoinNoAnswer,
                Some(_) => refusal(
                    *code,
                    &[
                        (WsErrorCode::ChannelFull, Key::VoiceChannelFull),
                        (WsErrorCode::Forbidden, Key::VoiceJoinForbidden),
                        (WsErrorCode::TimedOut, Key::VoiceTimedOut),
                        (WsErrorCode::NewMemberWait, Key::VoiceNewMember),
                        (WsErrorCode::VoiceError, Key::VoiceUnavailable),
                        (WsErrorCode::NotFound, Key::VoiceChannelGone),
                        // An archived one.
                        (WsErrorCode::BadRequest, Key::VoiceChannelGone),
                    ],
                    Key::VoiceJoinRefused,
                ),
            };
            (Error, Text::new(key))
        }
        VoiceNotice::Disconnected {
            end: CallEnd::OtherDevice,
            ..
        }
        | VoiceNotice::Failed {
            error: VoiceError::HeldElsewhere,
            ..
        } => (Info, Text::new(Key::VoiceElsewhere)),
        VoiceNotice::Disconnected { end, .. } => (Error, Text::new(call_ended(*end))),
        VoiceNotice::EndedWhileAway { .. } => (Info, Text::new(Key::VoiceEndedAway)),
        VoiceNotice::Failed {
            session,
            error: VoiceError::HolderRefused(peer),
            ..
        } => (Error, named(holder_refused(peer.trust), session, peer.user)),
        VoiceNotice::PeerBlocked { session, peer } => {
            (Warning, named(Key::VoicePeerBlocked, session, peer.user))
        }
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
        VoiceNotice::CameraKept => (Warning, Text::new(Key::CameraKept)),
        VoiceNotice::CameraRefused { code, .. } => {
            let own = [
                (WsErrorCode::VideoLimit, Key::CameraLimit),
                (WsErrorCode::Forbidden, Key::CameraNotAllowed),
                (WsErrorCode::TimedOut, Key::CameraTimedOut),
                (WsErrorCode::NewMemberWait, Key::CameraNewMember),
                (WsErrorCode::VoiceError, Key::VoiceUnavailable),
            ];
            let key = refusal(*code, &own, Key::CameraRefused);
            (Error, Text::new(key))
        }
        VoiceNotice::ScreenShare(problem) => (Error, share_problem(*problem)),
        VoiceNotice::ScreenShareLost => (Warning, Text::new(Key::ShareLost)),
        VoiceNotice::ScreenShareKept => (Warning, Text::new(Key::ShareKept)),
        // The window goes with its app, and that is said.
        VoiceNotice::SoundShare(SharedSound::Stream, SoundShareProblem::AppGone) => return None,
        VoiceNotice::SoundShare(SharedSound::Stream, _) => {
            (Warning, Text::new(Key::ShareSoundFailed))
        }
        VoiceNotice::SoundShare(SharedSound::Music, problem) => (Error, music_problem(*problem)),
        VoiceNotice::ScreenShareRefused { code, .. } => {
            let own = [
                (WsErrorCode::VideoLimit, Key::CameraLimit),
                (WsErrorCode::Forbidden, Key::ShareNotAllowed),
                (WsErrorCode::TimedOut, Key::ShareTimedOut),
                (WsErrorCode::NewMemberWait, Key::ShareNewMember),
                (WsErrorCode::VoiceError, Key::VoiceUnavailable),
            ];
            let key = refusal(*code, &own, Key::ShareRefused);
            (Error, Text::new(key))
        }
        VoiceNotice::PeerKeyChanged { session, user } => {
            (Warning, named(Key::VoicePeerKeyChanged, session, *user))
        }
    })
}

/// Why a join ended by the key of whoever holds the call's.
fn holder_refused(trust: PeerTrust) -> Key {
    match trust {
        PeerTrust::Blocked => Key::VoiceHolderBlocked,
        PeerTrust::StoreFailed => Key::VoiceHolderUnknown,
        _ => Key::VoiceHolderUnverified,
    }
}

/// `key` with the name of `user`.
fn about(
    key: Key,
    session: SessionId,
    user: UserId,
    models: &Entity<ViewModels>,
    cx: &App,
) -> Text {
    Text::new(key).arg("name", person_name(session, user, models.read(cx), cx))
}

/// The key `notice` is about, when the user can trust it.
fn key_to_review(notice: &VoiceNotice) -> Option<KeyReview> {
    let (session, peer) = match notice {
        VoiceNotice::PeerBlocked { session, peer }
        | VoiceNotice::Failed {
            session,
            error: VoiceError::HolderRefused(peer),
            ..
        } => (*session, peer),
        _ => return None,
    };
    (peer.trust == PeerTrust::Blocked && peer.key.is_some()).then(|| KeyReview {
        session,
        peer: peer.clone(),
    })
}

/// Why the server's side ended a call, or did not take it back.
fn call_ended(end: CallEnd) -> Key {
    let code = match end {
        CallEnd::OtherDevice => return Key::VoiceElsewhere,
        CallEnd::Moderator => return Key::VoiceKickedByModerator,
        CallEnd::ChannelGone => return Key::VoiceChannelGone,
        CallEnd::Unsaid => return Key::VoiceKicked,
        CallEnd::Refused(code) => code,
    };
    match code {
        WsErrorCode::Forbidden => Key::VoiceNoLongerAllowed,
        WsErrorCode::ChannelFull => Key::VoiceLostFull,
        WsErrorCode::PasswordRequired => Key::VoiceLostPassword,
        WsErrorCode::VoiceError => Key::VoiceUnavailable,
        WsErrorCode::NotFound | WsErrorCode::BadRequest => Key::VoiceChannelGone,
        _ => Key::VoiceKicked,
    }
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
        .and_then(|(list, user)| list.member(user))
        .filter(|x| !x.name.is_empty());
    match by {
        Some(by) => Text::new(Key::VoiceMovedBy)
            .arg("name", by.name.to_string())
            .arg("channel", channel),
        None => Text::new(Key::VoiceMoved).arg("channel", channel),
    }
}

/// Takes back what was said about `kind`: one works again.
fn trouble_is_over(kind: DeviceKind, cx: &mut App) {
    for status in [
        DeviceStatus::Missing,
        DeviceStatus::Failed,
        DeviceStatus::Refused,
    ] {
        if let Some((_, text)) = device(DeviceReport { kind, status }) {
            withdraw(text, cx);
        }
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
        (DeviceStatus::Refused, true) => (ToastKind::Error, Key::VoiceRecordRefused),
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
