//! What every view of a call shows alike: the mic and deafen buttons and the
//! state line.

use gpui::{App, Hsla};
use owncord_viewmodel::{CallFailure, OwnMic, PanelPhase, VoiceCall};

use crate::kit::IconName;
use crate::text::Key;
use crate::theme::Theme;

/// One of the two voice buttons as drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceButton {
    /// The glyph.
    pub icon: IconName,
    /// The tooltip.
    pub label: Key,
    /// Under a moderator's mute or deafen, which the user cannot lift.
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
/// moderator's mute or deafen and the AFK channel show the button off and
/// disabled, and say why; a microphone that waits for the push-to-talk key
/// says that.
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
        PhaseTone::Good => c.text_positive,
        PhaseTone::Bad => c.text_danger,
    }
}
