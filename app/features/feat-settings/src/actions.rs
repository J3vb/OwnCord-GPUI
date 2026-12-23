//! The key bindings of the settings window and of what this feature opens
//! over the server's screen.

use gpui::{App, KeyBinding, actions};
use owncord_ui::chrome::SHELL_CONTEXT;
use owncord_ui::overlay::OVERLAY_CONTEXT;

actions!(
    settings,
    [
        /// Closes the settings window (Escape).
        CloseSettings,
        /// Moves the focus to the search field (Ctrl+F).
        FindSetting,
        /// Opens the settings window (Ctrl+,).
        OpenSettings,
        /// Opens the list of shortcuts, and closes it again (Ctrl+/).
        ShowShortcuts
    ]
);

/// The key context of the settings window.
pub const SETTINGS_CONTEXT: &str = "Settings";

/// The key context of the list of shortcuts.
pub const SHORTCUTS_CONTEXT: &str = "Shortcuts";

/// Registers the bindings.
pub fn bind_keys(cx: &mut App) {
    // The server's screen, while no dialog lies over it.
    let screen = format!("{SHELL_CONTEXT} && !{OVERLAY_CONTEXT}");
    cx.bind_keys([
        KeyBinding::new("ctrl-,", OpenSettings, Some(&screen)),
        KeyBinding::new("ctrl-/", ShowShortcuts, Some(&screen)),
        KeyBinding::new("ctrl-/", ShowShortcuts, Some(SHORTCUTS_CONTEXT)),
        KeyBinding::new("escape", CloseSettings, Some(SETTINGS_CONTEXT)),
        KeyBinding::new("ctrl-f", FindSetting, Some(SETTINGS_CONTEXT)),
    ]);
}
