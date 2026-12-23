//! The table of keyboard shortcuts (D-148), in the current client's groups
//! and wording (J3vb/OwnCord `Client/src/lib/prefs/keybindCatalog.ts`). The
//! Keybinds page and the list Ctrl+/ opens both show it. A row names the
//! actions it stands for and reads their keys from the GPUI keymap, so it
//! shows the key that is bound now and is left out while its action has none
//! (no dead UI). Keys that a view handles itself, without a keymap action,
//! are listed as fixed keys.
//!
//! A feature that adds a shortcut adds one row to [`GROUPS`], beside the ones
//! it goes with, and binds its keys in `owncord-app/tests/keybinds.rs`.

use gpui::{App, Keystroke, Modifiers};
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

/// Every shortcut, in the current client's order.
pub const GROUPS: &[ShortcutGroup] = &[
    ShortcutGroup {
        title: Key::KeybindsNavigation,
        rows: &[
            Shortcut {
                label: Key::KeybindsQuickSwitcher,
                note: None,
                keys: Keys::Bound(&["chat::FocusSearch"]),
            },
            Shortcut {
                label: Key::KeybindsSearchMessages,
                note: None,
                keys: Keys::Bound(&["chat::FocusMessageSearch"]),
            },
            Shortcut {
                label: Key::KeybindsOpenSettings,
                note: None,
                keys: Keys::Bound(&["settings::OpenSettings"]),
            },
            Shortcut {
                label: Key::KeybindsShowShortcuts,
                note: None,
                keys: Keys::Bound(&["settings::ShowShortcuts"]),
            },
            Shortcut {
                label: Key::KeybindsNextChannel,
                note: None,
                keys: Keys::Bound(&["chat::PreviousChannel", "chat::NextChannel"]),
            },
            Shortcut {
                label: Key::KeybindsNextUnread,
                note: None,
                keys: Keys::Bound(&["chat::PreviousUnread", "chat::NextUnread"]),
            },
            Shortcut {
                label: Key::KeybindsCloseOverlay,
                note: None,
                keys: Keys::Bound(&["overlay::DismissOverlay", "settings::CloseSettings"]),
            },
            Shortcut {
                label: Key::KeybindsMarkChannelRead,
                note: Some(Key::KeybindsMarkChannelReadNote),
                keys: Keys::Fixed(&["escape"]),
            },
            Shortcut {
                label: Key::KeybindsMarkServerRead,
                note: None,
                keys: Keys::Bound(&["chat::MarkServerRead"]),
            },
            Shortcut {
                label: Key::KeybindsScrollChat,
                note: None,
                keys: Keys::Fixed(&["pageup", "pagedown"]),
            },
            Shortcut {
                label: Key::KeybindsPickMessage,
                note: Some(Key::KeybindsPickMessageNote),
                keys: Keys::Fixed(&["shift-tab"]),
            },
            Shortcut {
                label: Key::KeybindsZoom,
                note: None,
                keys: Keys::First(&["zoom::ZoomIn", "zoom::ZoomOut", "zoom::ResetZoom"]),
            },
            Shortcut {
                label: Key::KeybindsThemeOff,
                note: None,
                keys: Keys::Bound(&["themes::TurnOffTheme"]),
            },
        ],
    },
    ShortcutGroup {
        title: Key::KeybindsCommunication,
        rows: &[
            Shortcut {
                label: Key::KeybindsAcceptCall,
                note: Some(Key::KeybindsCallNote),
                keys: Keys::Fixed(&["ctrl-enter"]),
            },
            Shortcut {
                label: Key::KeybindsDeclineCall,
                note: Some(Key::KeybindsCallNote),
                keys: Keys::Fixed(&["escape"]),
            },
            Shortcut {
                label: Key::KeybindsToggleCamera,
                note: Some(Key::KeybindsInCallNote),
                keys: Keys::Bound(&["call::ToggleCamera"]),
            },
            Shortcut {
                label: Key::KeybindsFullScreen,
                note: Some(Key::KeybindsFullScreenNote),
                keys: Keys::First(&["call::ToggleFullScreen"]),
            },
        ],
    },
    ShortcutGroup {
        title: Key::KeybindsMessages,
        rows: &[
            Shortcut {
                label: Key::KeybindsAttachFiles,
                note: None,
                keys: Keys::Bound(&["chat::AttachFiles"]),
            },
            Shortcut {
                label: Key::KeybindsEmoji,
                note: None,
                keys: Keys::Bound(&["chat::OpenEmoji"]),
            },
            Shortcut {
                label: Key::KeybindsEditLast,
                note: Some(Key::KeybindsEditLastNote),
                keys: Keys::Fixed(&["up"]),
            },
            Shortcut {
                label: Key::KeybindsBold,
                note: None,
                keys: Keys::Fixed(&["ctrl-b"]),
            },
            Shortcut {
                label: Key::KeybindsItalic,
                note: None,
                keys: Keys::Fixed(&["ctrl-i"]),
            },
            Shortcut {
                label: Key::KeybindsUnderline,
                note: None,
                keys: Keys::Fixed(&["ctrl-u"]),
            },
            Shortcut {
                label: Key::KeybindsGifPicker,
                note: None,
                keys: Keys::Bound(&["chat::OpenGifs"]),
            },
        ],
    },
];

/// The key chips of `keys`: one per distinct key, in order. A bound row
/// takes every single-keystroke binding of its actions; an action with no
/// key adds none.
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
    }
    out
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
        "down" => "↓",
        "left" => "←",
        "right" => "→",
        "escape" => "Esc",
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
        assert_eq!(combo_text(&Modifiers::none(), "escape"), "Esc");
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
            assert_eq!(chips(close, cx), vec!["Esc".to_string()]);
            assert!(chips(Keys::Bound(&["chat::NoSuchAction"]), cx).is_empty());
            cx.bind_keys([gpui::KeyBinding::new(
                "ctrl-w",
                crate::actions::CloseSettings,
                None,
            )]);
            assert_eq!(
                chips(Keys::Bound(&["settings::CloseSettings"]), cx),
                vec!["Esc".to_string(), "Ctrl + W".to_string()],
                "a second key shows as a second chip"
            );
        });
    }
}
