//! A key the page lets the user pick: its setting, its name and what it is
//! called.

use gpui::SharedString;
use owncord_client::keybinds::{KeyAction, KeyCombo, Keys};
use owncord_client::platform::global_keys::{Backend, KeysStatus};
use owncord_client::settings::registry;
use owncord_ui::{Key, Text};

/// One of the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    Talk,
    Mute,
    Deafen,
    Action(KeyAction),
}

impl Slot {
    pub(crate) const ALL: [Self; 11] = [
        Self::Talk,
        Self::Mute,
        Self::Deafen,
        Self::Action(KeyAction::Camera),
        Self::Action(KeyAction::ScreenShare),
        Self::Action(KeyAction::Disconnect),
        Self::Action(KeyAction::Streamer),
        Self::Action(KeyAction::Search),
        Self::Action(KeyAction::Upload),
        Self::Action(KeyAction::Emoji),
        Self::Action(KeyAction::Gif),
    ];

    pub(super) fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }

    pub(super) fn setting(self) -> &'static str {
        match self {
            Self::Talk => registry::PUSH_TO_TALK_KEY,
            Self::Mute => registry::MUTE_KEY,
            Self::Deafen => registry::DEAFEN_KEY,
            Self::Action(action) => action.setting(),
        }
    }

    pub(super) fn label(self) -> Key {
        match self {
            Self::Talk => Key::VoiceKeyTalk,
            Self::Mute => Key::KeybindsToggleMute,
            Self::Deafen => Key::KeybindsToggleDeafen,
            Self::Action(KeyAction::Camera) => Key::KeybindsToggleCamera,
            Self::Action(KeyAction::ScreenShare) => Key::KeybindsToggleScreenShare,
            Self::Action(KeyAction::Disconnect) => Key::KeybindsDisconnect,
            Self::Action(KeyAction::Streamer) => Key::StreamerKey,
            Self::Action(KeyAction::Search) => Key::KeybindsSearchMessages,
            Self::Action(KeyAction::Upload) => Key::KeybindsAttachFiles,
            Self::Action(KeyAction::Emoji) => Key::KeybindsEmoji,
            Self::Action(KeyAction::Gif) => Key::KeybindsGifPicker,
        }
    }

    /// The end of its element ids.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Talk => "talk",
            Self::Mute => "mute",
            Self::Deafen => "deafen",
            Self::Action(KeyAction::Camera) => "camera",
            Self::Action(KeyAction::ScreenShare) => "screen-share",
            Self::Action(KeyAction::Disconnect) => "disconnect",
            Self::Action(KeyAction::Streamer) => "streamer",
            Self::Action(KeyAction::Search) => "search",
            Self::Action(KeyAction::Upload) => "upload",
            Self::Action(KeyAction::Emoji) => "emoji",
            Self::Action(KeyAction::Gif) => "gif",
        }
    }
}

/// What the key of `slot` is called: by the desktop where it holds it, else
/// by the saved key. `None` without one.
pub(crate) fn named(slot: Slot, keys: &Keys, status: &KeysStatus) -> Option<SharedString> {
    if status.backend == Backend::Portal {
        let theirs = match slot {
            Slot::Talk => &status.triggers.push_to_talk,
            Slot::Mute => &status.triggers.mute,
            Slot::Deafen => &status.triggers.deafen,
            Slot::Action(_) => &None,
        };
        if let Some(name) = theirs {
            return Some(SharedString::from(name.to_string()));
        }
        if status.unnamed && matches!(slot, Slot::Mute | Slot::Deafen) {
            return Some(Text::new(Key::KeybindsSetInDesktop).resolve());
        }
    }
    let voice = |key| KeyCombo::ctrl_shift(key).label();
    match slot {
        Slot::Talk => keys.talk.map(|k| k.name()),
        Slot::Mute => keys.mute.map(voice),
        Slot::Deafen => keys.deafen.map(voice),
        Slot::Action(action) => keys.of(action).map(KeyCombo::label),
    }
    .map(SharedString::from)
}
