//! What every view of a call shows alike: its name, the mic and deafen buttons
//! and the state line.

use gpui::{App, Hsla, SharedString};
use owncord_client::types::{CallStatus, SessionId, UserId};
use owncord_viewmodel::{
    CallExtra, CallFailure, OwnMic, PanelPhase, ViewModels, VoiceCall, WhyOff,
};

use crate::kit::IconName;
use crate::text::{Key, Text, UserText};
use crate::theme::Theme;

mod room;

pub use room::{RoomShield, joined, room_security, room_users};

/// The name of the call on the screen: its channel's, that of the conversation
/// for a direct call, or a general word while neither is known, as when the
/// conversation was closed during its call.
pub fn call_name(voice: &VoiceCall) -> SharedString {
    match voice.channel_name() {
        Some(name) => SharedString::from(name.to_string()),
        None => Text::new(Key::CallUnnamed).resolve(),
    }
}

/// One of the two voice buttons as drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceButton {
    /// The glyph.
    pub icon: IconName,
    /// The tooltip.
    pub label: Key,
    /// Something the user cannot lift holds it, as a moderator's mute.
    pub disabled: bool,
}

/// The mic and deafen buttons (UI-14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceButtons {
    /// Mute and unmute.
    pub mic: VoiceButton,
    /// Deafen and undeafen.
    pub deafen: VoiceButton,
}

/// The buttons for `voice`, as the current client's user bar: a
/// moderator's mute or deafen, the AFK channel, a missing right and a missing
/// microphone show the button off and disabled, and say why; one that cannot
/// be sent for now looks off and says so, and a microphone that waits for the
/// push-to-talk key says that.
pub fn voice_buttons(voice: &VoiceCall) -> VoiceButtons {
    let (controls, moderation, own) = (voice.controls(), voice.moderation(), voice.own_mic());
    let mic = VoiceButton {
        icon: if own.is_users() {
            IconName::Mic
        } else {
            IconName::MicOff
        },
        label: match own {
            OwnMic::MutedByModerator if moderation.muted => Key::MutedByModerator,
            OwnMic::MutedByModerator => Key::DeafenedByModerator,
            OwnMic::AfkLocked => Key::MicAfkLocked,
            OwnMic::NotAllowed => Key::MicNotAllowed,
            OwnMic::NoMicrophone => Key::MicListenOnly,
            OwnMic::Muted if controls.deafened() => Key::MicDeafened,
            OwnMic::Muted => Key::Unmute,
            OwnMic::NotSent => Key::VoiceMicNotSent,
            OwnMic::WaitsForKey => Key::MicWaitsForKey,
            OwnMic::Open => Key::Mute,
        },
        disabled: own.locked(),
    };
    let deafen = if moderation.deafened {
        VoiceButton {
            icon: IconName::HeadphoneOff,
            label: Key::DeafenedByModerator,
            disabled: true,
        }
    } else if controls.deafened() {
        VoiceButton {
            icon: IconName::HeadphoneOff,
            label: Key::Undeafen,
            disabled: false,
        }
    } else {
        VoiceButton {
            icon: IconName::Headphones,
            label: Key::Deafen,
            disabled: false,
        }
    };
    VoiceButtons { mic, deafen }
}

/// Why the user's microphone is closed in the call they are in, for the place
/// that shows its level; `None` when it is not, or without a call.
pub fn mic_closed(voice: &VoiceCall) -> Option<Key> {
    if *voice.status() == CallStatus::Idle {
        return None;
    }
    match voice.own_mic() {
        OwnMic::Open | OwnMic::WaitsForKey => None,
        OwnMic::Muted => Some(Key::MicLevelMuted),
        _ => Some(voice_buttons(voice).mic.label),
    }
}

/// What the button for `what` says: what a press does, or why it is `off`.
pub fn extra_text(what: CallExtra, on: bool, off: Option<WhyOff>) -> Key {
    match (off, what) {
        (Some(WhyOff::Joining), _) => Key::VoiceConnecting,
        (Some(WhyOff::NotAllowed), CallExtra::Camera) => Key::CameraNotAllowed,
        (Some(WhyOff::NotAllowed), CallExtra::Screen) => Key::ShareNotAllowed,
        (Some(WhyOff::NotAllowed), CallExtra::Music) => Key::MusicNotAllowed,
        (Some(WhyOff::VideoLimit), _) => Key::CameraLimit,
        (None, CallExtra::Camera) if on => Key::CallCameraOff,
        (None, CallExtra::Camera) => Key::CallCameraOn,
        (None, CallExtra::Screen) if on => Key::ShareButtonOn,
        (None, CallExtra::Screen) => Key::ShareButton,
        (None, CallExtra::Music) if on => Key::MusicStop,
        (None, CallExtra::Music) => Key::MusicShare,
    }
}

/// The state line of `session`'s call, with its colour.
pub fn phase_line(
    phase: PanelPhase,
    session: SessionId,
    models: &ViewModels,
    cx: &App,
) -> (SharedString, PhaseTone) {
    let (key, tone) = phase_text(phase);
    let text = Text::new(key);
    let text = match phase {
        PanelPhase::Waiting(user) => text.arg("name", person_name(session, user, models, cx)),
        _ => text,
    };
    (text.resolve(), tone)
}

/// What somebody is called where their key matters: their username, as
/// anybody can pick any nickname.
pub fn person_name(
    session: SessionId,
    user: UserId,
    models: &ViewModels,
    cx: &App,
) -> SharedString {
    models.username(session, user, cx).map_or_else(
        || Text::new(Key::VoiceUnknownMember).resolve(),
        |n| UserText::new(n.to_string()).0,
    )
}

/// The state line's text and colour for `phase`.
pub fn phase_text(phase: PanelPhase) -> (Key, PhaseTone) {
    match phase {
        PanelPhase::Connecting => (Key::VoiceConnecting, PhaseTone::Neutral),
        PanelPhase::Waiting(_) => (Key::VoiceWaiting, PhaseTone::Pending),
        PanelPhase::Securing => (Key::VoiceSecuring, PhaseTone::Pending),
        PanelPhase::Connected => (Key::VoiceConnected, PhaseTone::Good),
        PanelPhase::Reconnecting => (Key::VoiceReconnecting, PhaseTone::Pending),
        PanelPhase::Failed(CallFailure::JoinFailed) => (Key::VoiceJoinFailed, PhaseTone::Bad),
        PanelPhase::Failed(CallFailure::Lost) => (Key::VoiceLost, PhaseTone::Bad),
        PanelPhase::Failed(CallFailure::NotSecured) => (Key::VoiceNotSecured, PhaseTone::Bad),
        PanelPhase::Failed(CallFailure::Disconnected) => (Key::VoiceDisconnected, PhaseTone::Bad),
    }
}

/// The mark of a call whose media is encrypted, and what it means: not
/// "Secured" while the sound of `not_decrypted` people does not decrypt.
pub fn secured_text(not_decrypted: usize) -> (Text, Key) {
    match not_decrypted {
        0 => (Text::new(Key::VoiceSecured), Key::VoiceSecuredTooltip),
        n => (
            Text::new(Key::VoiceNotDecrypted).arg("count", n.to_string()),
            Key::VoiceNotDecryptedTooltip,
        ),
    }
}

/// The state line's colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhaseTone {
    /// Joining: the muted text colour.
    Neutral,
    /// Securing or reconnecting: amber, as the current client.
    Pending,
    /// Connected: green.
    Good,
    /// No media: red.
    Bad,
}

/// The colour of `tone`.
pub fn tone_color(tone: PhaseTone, cx: &App) -> Hsla {
    let c = Theme::of(cx).colors;
    match tone {
        PhaseTone::Neutral => c.text_muted,
        PhaseTone::Pending => c.text_warning,
        PhaseTone::Good => c.text_positive,
        PhaseTone::Bad => c.text_danger,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use owncord_client::types::{
        CallMedia, ChannelId, JoinAttempt, RequestId, SessionId, VoiceOwner,
    };
    use owncord_viewmodel::Moderation;

    use super::*;

    fn held(media: CallMedia) -> VoiceCall {
        let mut call = VoiceCall::new();
        let owner = VoiceOwner {
            session_id: SessionId::new(1).unwrap(),
            channel: ChannelId::new(10).unwrap(),
            join_attempt: JoinAttempt(1),
            request_id: RequestId::from_random_bytes([1; 16]),
        };
        let status = CallStatus::Held {
            owner,
            media,
            moved: false,
        };
        call.set_status(status, Instant::now());
        call
    }

    #[test]
    fn a_closed_microphone_says_what_closes_it() {
        assert_eq!(mic_closed(&VoiceCall::new()), None);
        assert_eq!(mic_closed(&held(CallMedia::default())), None);
        let listens = CallMedia {
            listen_only: true,
            ..CallMedia::default()
        };
        assert_eq!(mic_closed(&held(listens)), Some(Key::MicNotAllowed));
        let without = CallMedia {
            no_microphone: true,
            ..CallMedia::default()
        };
        assert_eq!(mic_closed(&held(without)), Some(Key::MicListenOnly));

        let not_sent = CallMedia {
            mic_not_sent: true,
            ..CallMedia::default()
        };
        let mut call = held(not_sent);
        assert_eq!(mic_closed(&call), Some(Key::VoiceMicNotSent));
        let mic = voice_buttons(&call).mic;
        assert_eq!((mic.icon, mic.disabled), (IconName::MicOff, false));

        let _ = call.controls_mut().toggle_mute(Moderation::default());
        assert_eq!(mic_closed(&call), Some(Key::MicLevelMuted));
        for (muted, deafened, want) in [
            (true, false, Key::MutedByModerator),
            (true, true, Key::MutedByModerator),
            (false, true, Key::DeafenedByModerator),
        ] {
            call.set_moderation(Moderation { muted, deafened });
            assert_eq!(mic_closed(&call), Some(want));
            let mic = voice_buttons(&call).mic;
            assert!(mic.disabled && mic.label == want);
        }
    }
}
