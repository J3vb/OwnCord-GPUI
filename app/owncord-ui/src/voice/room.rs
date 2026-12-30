//! The voice room of the call on one line: how it is secured and how many
//! people are in it, for Room Info and the call's own buttons.
//!
//! What it says follows J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/deck/roomInfoModel.ts`.

use gpui::{App, Hsla, SharedString};
use owncord_viewmodel::{CallFailure, PanelPhase, RoomInfo};

use super::{PhaseTone, phase_text, secured_text};
use crate::text::{Key, Text};
use crate::theme::Theme;

/// The colour of [`room_security`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomShield {
    /// Somebody's key is not trusted.
    Blocked,
    /// Somebody's sound does not decrypt, or their new key is not confirmed.
    Look,
    /// As the call itself.
    Call(PhaseTone),
}

impl RoomShield {
    /// The colour itself.
    pub fn color(self, cx: &App) -> Hsla {
        let c = Theme::of(cx).colors;
        match self {
            Self::Blocked | Self::Call(PhaseTone::Bad) => c.red,
            Self::Call(PhaseTone::Good) => c.green,
            Self::Look | Self::Call(_) => c.yellow,
        }
    }
}

/// How the call is secured, or whose key needs a look.
pub fn room_security(info: &RoomInfo) -> (Text, RoomShield) {
    let phase = info.phase;
    let count = |key, n: usize| Text::new(key).arg("count", n.to_string());
    if phase == PanelPhase::Connected && info.blocked > 0 {
        return (
            count(Key::RoomInfoBlocked, info.blocked),
            RoomShield::Blocked,
        );
    }
    if phase == PanelPhase::Connected && info.not_decrypted > 0 {
        return (secured_text(info.not_decrypted).0, RoomShield::Look);
    }
    if phase == PanelPhase::Connected && info.new_keys > 0 {
        return (count(Key::RoomInfoNewKey, info.new_keys), RoomShield::Look);
    }
    let (key, tone) = phase_text(phase);
    let key = match phase {
        PanelPhase::Failed(CallFailure::NotSecured) => Key::RoomInfoUnsecured,
        PanelPhase::Failed(_) => Key::VoiceDisconnected,
        PanelPhase::Connected => Key::VoiceSecured,
        // The panel says for whom.
        PanelPhase::Waiting(_) => Key::VoiceConnecting,
        _ => key,
    };
    (Text::new(key), RoomShield::Call(tone))
}

/// How many are in the room, and of how many where it has a limit: "4/8".
pub fn room_users(info: &RoomInfo) -> SharedString {
    let count = info.people.to_string();
    match info.limit {
        0 => count.into(),
        max => format!("{count}/{max}").into(),
    }
}

/// The parts of a value on one line.
pub fn joined(parts: &[SharedString]) -> SharedString {
    parts.join(" \u{b7} ").into()
}
