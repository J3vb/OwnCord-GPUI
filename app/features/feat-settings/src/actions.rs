//! The settings window's key bindings.

use gpui::{App, KeyBinding, actions};

actions!(
    settings,
    [
        /// Closes the settings window (Escape).
        CloseSettings,
        /// Moves the focus to the search field (Ctrl+F).
        FindSetting
    ]
);

/// The key context of the settings window.
pub const SETTINGS_CONTEXT: &str = "Settings";

/// Registers the bindings.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", CloseSettings, Some(SETTINGS_CONTEXT)),
        KeyBinding::new("ctrl-f", FindSetting, Some(SETTINGS_CONTEXT)),
    ]);
}
