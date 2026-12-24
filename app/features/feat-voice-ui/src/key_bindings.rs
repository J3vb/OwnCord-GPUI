//! The call's GPUI key actions and the keys they are bound to.

use gpui::{App, KeyBinding, actions};
use owncord_ui::chrome::SETTINGS_CONTEXT;
use owncord_ui::kit::Paste;
use owncord_ui::overlay::OVERLAY_CONTEXT;

use crate::popout;

actions!(
    call,
    [
        /// Turns the camera on, by way of its preview, or off.
        ToggleCamera,
        /// Shows the tile under the pointer, or the one on the stage, over
        /// the whole screen, or ends that.
        ToggleFullScreen,
    ]
);

/// The key context of the call view.
pub const CALL_CONTEXT: &str = "CallView";

/// Registers the bindings.
pub fn bind_keys(cx: &mut App) {
    // Somewhere in the settings or a dialog. Said this way it goes before the
    // binding for everywhere, whatever in there has the keyboard.
    let covered = format!("!(!({SETTINGS_CONTEXT} || {OVERLAY_CONTEXT}))");
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-v", ToggleCamera, None),
        // The preview would open under them: the keys paste, as outside a
        // call.
        KeyBinding::new("ctrl-shift-v", Paste, Some(&covered)),
        KeyBinding::new("f", ToggleFullScreen, Some(CALL_CONTEXT)),
        KeyBinding::new("f", ToggleFullScreen, Some(popout::POP_OUT_CONTEXT)),
    ]);
}
