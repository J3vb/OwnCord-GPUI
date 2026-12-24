//! What every view of a call shows alike: its name, the mic and deafen buttons
//! and the state line.

use gpui::{App, Hsla, SharedString};
use owncord_viewmodel::{CallExtra, CallFailure, OwnMic, PanelPhase, VoiceCall, WhyOff};

use crate::kit::IconName;
use crate::text::{Key, Text};
use crate::theme::Theme;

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
/// microphone show the button off and disabled, and say why; a microphone
/// that waits for the push-to-talk key says that.
pub fn voice_buttons(voice: &VoiceCall) -> VoiceButtons {
    let (controls, moderation, own) = (voice.controls(), voice.moderation(), voice.own_mic());
    let mic = VoiceButton {
        icon: if own.is_users() {
            IconName::Mic
        } else {
            IconName::MicOff
        },
        label: match own {
            OwnMic::MutedByModerator => Key::MutedByModerator,
            OwnMic::AfkLocked => Key::MicAfkLocked,
            OwnMic::NotAllowed => Key::MicNotAllowed,
            OwnMic::NoMicrophone => Key::MicListenOnly,
            OwnMic::Muted => Key::Unmute,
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

/// The state line's text and colour for `phase`.
pub fn phase_text(phase: PanelPhase) -> (Key, PhaseTone) {
    match phase {
        PanelPhase::Connecting => (Key::VoiceConnecting, PhaseTone::Neutral),
        PanelPhase::Securing => (Key::VoiceSecuring, PhaseTone::Pending),
        PanelPhase::Connected => (Key::VoiceConnected, PhaseTone::Good),
        PanelPhase::Reconnecting => (Key::VoiceReconnecting, PhaseTone::Pending),
        PanelPhase::Failed(CallFailure::JoinFailed) => (Key::VoiceJoinFailed, PhaseTone::Bad),
        PanelPhase::Failed(CallFailure::Lost) => (Key::VoiceLost, PhaseTone::Bad),
        PanelPhase::Failed(CallFailure::NotSecured) => (Key::VoiceNotSecured, PhaseTone::Bad),
        PanelPhase::Failed(CallFailure::Disconnected) => (Key::VoiceDisconnected, PhaseTone::Bad),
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
        PhaseTone::Good => c.green,
        PhaseTone::Bad => c.text_danger,
    }
}
