//! The voice keys: the setting, the name and the first key of each.

use owncord_client::platform::global_keys::KeyCode;
use owncord_client::settings::registry;
use owncord_ui::Key;

/// One of the voice keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Slot {
    Talk,
    Mute,
    Deafen,
    Disconnect,
    Streamer,
}

impl Slot {
    pub(super) const ALL: [Self; 5] = [
        Self::Talk,
        Self::Mute,
        Self::Deafen,
        Self::Disconnect,
        Self::Streamer,
    ];

    pub(super) fn setting(self) -> &'static str {
        match self {
            Self::Talk => registry::PUSH_TO_TALK_KEY,
            Self::Mute => registry::MUTE_KEY,
            Self::Deafen => registry::DEAFEN_KEY,
            Self::Disconnect => registry::DISCONNECT_KEY,
            Self::Streamer => registry::STREAMER_KEY,
        }
    }

    pub(super) fn label(self) -> Key {
        match self {
            Self::Talk => Key::VoiceKeyTalk,
            Self::Mute => Key::Mute,
            Self::Deafen => Key::Deafen,
            Self::Disconnect => Key::VoiceKeyDisconnect,
            Self::Streamer => Key::StreamerKey,
        }
    }

    /// The end of its element ids.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Talk => "talk",
            Self::Mute => "mute",
            Self::Deafen => "deafen",
            Self::Disconnect => "disconnect",
            Self::Streamer => "streamer",
        }
    }

    /// Works only while the app is in front, and has no key at first.
    pub(super) const fn here_only(self) -> bool {
        matches!(self, Self::Disconnect | Self::Streamer)
    }

    /// The code it has at first; 0 is no key.
    pub(super) fn default_code(self) -> i64 {
        registry::find(self.setting())
            .and_then(|d| d.default.as_int())
            .unwrap_or(0)
    }

    /// The key of a stored code, if it can be this one.
    pub(super) fn key(self, code: i64) -> Option<KeyCode> {
        let code = i32::try_from(code).ok()?;
        match self {
            Self::Talk => KeyCode::push_to_talk(code),
            _ => KeyCode::shortcut(code),
        }
    }
}
