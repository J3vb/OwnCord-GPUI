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
        /// The camera's keys where its preview would open under something:
        /// off with a camera that is on, else they paste.
        CameraOffOrPaste,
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
        // The preview would open under them.
        KeyBinding::new("ctrl-shift-v", CameraOffOrPaste, Some(&covered)),
        KeyBinding::new("f", ToggleFullScreen, Some(CALL_CONTEXT)),
        KeyBinding::new("f", ToggleFullScreen, Some(popout::POP_OUT_CONTEXT)),
    ]);
}

/// Pastes where the keyboard is, once the window is done with the key press
/// that asked for it.
pub(crate) fn paste(cx: &mut App) {
    cx.defer(|cx| cx.dispatch_action(&Paste));
}
