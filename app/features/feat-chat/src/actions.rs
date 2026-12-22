//! The shell's keyboard actions (section 10.7). Key ids follow the current
//! client's catalog (J3vb/OwnCord `Client/src/lib/prefs/keybindCatalog.ts`):
//! Alt+Up/Down for the previous and next channel, Ctrl+K and Ctrl+F for the
//! search field.

use gpui::{App, KeyBinding, actions};

actions!(
    chat,
    [
        /// Opens the next text channel.
        NextChannel,
        /// Opens the previous text channel.
        PreviousChannel,
        /// Shows or hides the member list.
        ToggleMembers,
        /// Focuses the search field for jumping (UI-09).
        FocusSearch,
        /// Focuses the search field for message search (UI-09).
        FocusMessageSearch,
    ]
);

/// The key context of the server shell.
pub const SHELL_CONTEXT: &str = "ServerShell";

/// Registers the shell's key bindings.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("alt-down", NextChannel, Some(SHELL_CONTEXT)),
        KeyBinding::new("alt-up", PreviousChannel, Some(SHELL_CONTEXT)),
        KeyBinding::new("ctrl-k", FocusSearch, Some(SHELL_CONTEXT)),
        KeyBinding::new("ctrl-f", FocusMessageSearch, Some(SHELL_CONTEXT)),
    ]);
}
