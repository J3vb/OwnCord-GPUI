//! The table of keyboard shortcuts (D-148, D-630), in the current client's
//! groups, order and wording (J3vb/OwnCord
//! `Client/src/lib/prefs/keybindCatalog.ts`). The Keybinds page and the list
//! Ctrl+/ opens both show it. A row the user picks a key for names its
//! [`KeyAction`]; the others name the actions they stand for and read their
//! keys from the GPUI keymap, so they show the key that is bound now and are
//! left out while their action has none (no dead UI). Keys that a view
//! handles itself, without a keymap action, are listed as fixed keys.
//!
//! A feature that adds a shortcut adds one row to [`GROUPS`], beside the ones
//! it goes with, and binds its keys in `owncord-app/tests/keybinds.rs`.

use gpui::{App, Keystroke, Modifiers};
use owncord_client::keybinds::KeyAction;
use owncord_ui::Key;

/// Where a row's keys come from.
#[derive(Debug, Clone, Copy)]
pub enum Keys {
    /// The keys bound to these actions (GPUI action names), in this order.
    Bound(&'static [&'static str]),
    /// The first key of each of these actions, where the others are only
    /// that key on another keyboard.
    First(&'static [&'static str]),
    /// Keys a view reads itself: GPUI keystroke strings such as `ctrl-enter`.
    Fixed(&'static [&'static str]),
    /// The key the user picks.
    Chosen(KeyAction),
    /// The mute shortcut, which the user picks too.
    Mute,
    /// The deafen shortcut, likewise.
    Deafen,
}

/// One shortcut row.
#[derive(Debug, Clone, Copy)]
pub struct Shortcut {
    /// What it does.
    pub label: Key,
    /// When it works, if not everywhere.
    pub note: Option<Key>,
    /// Its keys.
    pub keys: Keys,
}

/// A group of rows under one heading.
#[derive(Debug, Clone, Copy)]
pub struct ShortcutGroup {
    /// The heading.
    pub title: Key,
    /// The rows, in screen order.
    pub rows: &'static [Shortcut],
}

const fn row(label: Key, keys: Keys) -> Shortcut {
    Shortcut {
        label,
        note: None,
        keys,
    }
}

const fn noted(label: Key, note: Key, keys: Keys) -> Shortcut {
    Shortcut {
        label,
        note: Some(note),
        keys,
    }
}

const NAVIGATION: &[Shortcut] = &[
    row(
        Key::KeybindsQuickSwitcher,
        Keys::Bound(&["chat::FocusSearch"]),
    ),
    row(Key::KeybindsSearchMessages, Keys::Chosen(KeyAction::Search)),
    row(
        Key::KeybindsOpenSettings,
        Keys::Bound(&["settings::OpenSettings"]),
    ),
    row(
        Key::KeybindsShowShortcutsRow,
        Keys::Bound(&["settings::ShowShortcuts"]),
    ),
    row(
        Key::KeybindsNextChannel,
        Keys::Bound(&["chat::PreviousChannel", "chat::NextChannel"]),
    ),
    row(
        Key::KeybindsNextUnread,
        Keys::Bound(&["chat::PreviousUnread", "chat::NextUnread"]),
    ),
    row(
        Key::KeybindsCloseOverlay,
        Keys::Bound(&["overlay::DismissOverlay", "settings::CloseSettings"]),
    ),
    row(Key::KeybindsMarkChannelRead, Keys::Fixed(&["escape"])),
    row(
        Key::KeybindsMarkServerRead,
        Keys::Bound(&["chat::MarkServerRead"]),
    ),
    row(
        Key::KeybindsScrollChat,
        Keys::Fixed(&["pageup", "pagedown"]),
    ),
    noted(
        Key::KeybindsPickMessage,
        Key::KeybindsPickMessageNote,
        Keys::Fixed(&["shift-tab"]),
    ),
    row(
        Key::KeybindsZoom,
        Keys::First(&["zoom::ZoomIn", "zoom::ZoomOut", "zoom::ResetZoom"]),
    ),
    row(
        Key::KeybindsThemeOff,
        Keys::Bound(&["themes::TurnOffTheme"]),
    ),
];

const COMMUNICATION: &[Shortcut] = &[
    row(Key::KeybindsToggleMute, Keys::Mute),
    row(Key::KeybindsToggleDeafen, Keys::Deafen),
    row(Key::KeybindsToggleCamera, Keys::Chosen(KeyAction::Camera)),
    row(
        Key::KeybindsToggleScreenShare,
        Keys::Chosen(KeyAction::ScreenShare),
    ),
    row(Key::KeybindsDisconnect, Keys::Chosen(KeyAction::Disconnect)),
    row(Key::StreamerKey, Keys::Chosen(KeyAction::Streamer)),
    noted(
        Key::KeybindsAcceptCall,
        Key::KeybindsCallNote,
        Keys::Fixed(&["ctrl-enter"]),
    ),
    noted(
        Key::KeybindsDeclineCall,
        Key::KeybindsCallNote,
        Keys::Fixed(&["escape"]),
    ),
    noted(
        Key::KeybindsFullScreen,
        Key::KeybindsFullScreenNote,
        Keys::First(&["call::ToggleFullScreen"]),
    ),
];

const MESSAGES: &[Shortcut] = &[
    row(Key::KeybindsAttachFiles, Keys::Chosen(KeyAction::Upload)),
    row(Key::KeybindsEmoji, Keys::Chosen(KeyAction::Emoji)),
    row(Key::KeybindsGifPicker, Keys::Chosen(KeyAction::Gif)),
    row(Key::KeybindsEditLast, Keys::Fixed(&["arrowup"])),
    row(Key::KeybindsBold, Keys::Fixed(&["ctrl-b"])),
    row(Key::KeybindsItalic, Keys::Fixed(&["ctrl-i"])),
    row(Key::KeybindsUnderline, Keys::Fixed(&["ctrl-u"])),
];

/// Every shortcut, in the current client's order.
pub const GROUPS: &[ShortcutGroup] = &[
    ShortcutGroup {
        title: Key::KeybindsNavigation,
        rows: NAVIGATION,
    },
    ShortcutGroup {
        title: Key::KeybindsCommunication,
        rows: COMMUNICATION,
    },
    ShortcutGroup {
        title: Key::KeybindsMessages,
        rows: MESSAGES,
    },
];

/// The key chips of `keys`: one per distinct key, in order. A bound row
/// takes every single-keystroke binding of its actions; an action with no
/// key adds none, and neither does a key the user picks (the store has it,
/// not the keymap).
pub fn chips(keys: Keys, cx: &App) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: String| {
        if !out.contains(&s) {
            out.push(s);
        }
    };
    match keys {
        Keys::Bound(actions) | Keys::First(actions) => {
            let keymap = cx.key_bindings();
            let keymap = keymap.borrow();
            for name in actions {
                for binding in keymap.bindings() {
                    if binding.action().name() != *name {
                        continue;
                    }
                    if let [stroke] = binding.keystrokes() {
                        push(combo_text(stroke.modifiers(), stroke.key()));
                        if matches!(keys, Keys::First(_)) {
                            break;
                        }
                    }
                }
            }
        }
        Keys::Fixed(strokes) => {
            for stroke in strokes.iter().filter_map(|s| Keystroke::parse(s).ok()) {
                push(combo_text(&stroke.modifiers, &stroke.key));
            }
        }
        Keys::Chosen(_) | Keys::Mute | Keys::Deafen => {}
    }
    out
}

/// The chips as one, where they hold the same modifiers: `Alt + ↑ / ↓`.
pub fn joined(chips: Vec<String>) -> Vec<String> {
    let split = |s: &str| {
        s.rsplit_once(" + ")
            .map_or(("", s), |(a, b)| (a, b))
            .0
            .len()
    };
    let Some(first) = chips.first() else {
        return chips;
    };
    let held = &first[..split(first)];
    if chips.len() < 2 || chips.iter().any(|c| &c[..split(c)] != held) {
        return chips;
    }
    let skip = if held.is_empty() { 0 } else { held.len() + 3 };
    let rest = chips.iter().skip(1).filter_map(|c| c.get(skip..));
    vec![rest.fold(first.clone(), |all, key| all + " / " + key)]
}

/// A key as the current client writes it: `Ctrl + K`, `Alt + ↑`, `Esc`.
pub fn combo_text(modifiers: &Modifiers, key: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    if modifiers.control {
        parts.push("Ctrl".into());
    }
    if modifiers.alt {
        parts.push("Alt".into());
    }
    if modifiers.shift {
        parts.push("Shift".into());
    }
    if modifiers.platform {
        parts.push(
            if cfg!(target_os = "windows") {
                "Win"
            } else {
                "Super"
            }
            .into(),
        );
    }
    parts.push(key_name(key));
    parts.join(" + ")
}

fn key_name(key: &str) -> String {
    let named = match key {
        "up" => "↑",
        "arrowup" => "Arrow Up",
        "down" => "↓",
        "left" => "←",
        "right" => "→",
        "escape" => "Escape",
        "enter" => "Enter",
        "space" => "Space",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "pageup" => "Page Up",
        "pagedown" => "Page Down",
        "home" => "Home",
        "end" => "End",
        "," => ",",
        "/" => "/",
        _ => "",
    };
    if !named.is_empty() {
        return named.into();
    }
    let mut chars = key.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_read_as_in_the_current_client() {
        let ctrl = Modifiers::control();
        let alt = Modifiers::alt();
        assert_eq!(combo_text(&ctrl, "k"), "Ctrl + K");
        assert_eq!(combo_text(&alt, "up"), "Alt + ↑");
        assert_eq!(combo_text(&Modifiers::none(), "escape"), "Escape");
        assert_eq!(
            combo_text(&Modifiers::control_shift(), "f1"),
            "Ctrl + Shift + F1"
        );
        assert_eq!(combo_text(&ctrl, "pagedown"), "Ctrl + Page Down");
    }

    #[gpui::test]
    fn a_row_shows_the_bound_key_once_and_hides_without_one(cx: &mut gpui::TestAppContext) {
        cx.update(crate::actions::bind_keys);
        cx.update(|cx| {
            assert_eq!(
                chips(Keys::Fixed(&["ctrl-enter", "pageup"]), cx),
                vec!["Ctrl + Enter".to_string(), "Page Up".to_string()]
            );
            let close = Keys::Bound(&["settings::CloseSettings", "settings::CloseSettings"]);
            assert_eq!(chips(close, cx), vec!["Escape".to_string()]);
            assert!(chips(Keys::Bound(&["chat::NoSuchAction"]), cx).is_empty());
            cx.bind_keys([gpui::KeyBinding::new(
                "ctrl-w",
                crate::actions::CloseSettings,
                None,
            )]);
            assert_eq!(
                chips(Keys::Bound(&["settings::CloseSettings"]), cx),
                vec!["Escape".to_string(), "Ctrl + W".to_string()],
                "a second key shows as a second chip"
            );
        });
    }

    #[test]
    fn keys_with_the_same_modifiers_share_a_chip() {
        let text = |chips: &[&str]| joined(chips.iter().map(ToString::to_string).collect());
        assert_eq!(text(&["Alt + ↑", "Alt + ↓"]), ["Alt + ↑ / ↓"]);
        assert_eq!(text(&["Page Up", "Page Down"]), ["Page Up / Page Down"]);
        assert_eq!(
            text(&["Ctrl + +", "Ctrl + -", "Ctrl + 0"]),
            ["Ctrl + + / - / 0"]
        );
        assert_eq!(text(&["Escape", "Ctrl + W"]), ["Escape", "Ctrl + W"]);
        assert!(text(&[]).is_empty());
    }
}
