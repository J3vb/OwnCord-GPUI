//! The call's GPUI key actions and the keys they are bound to.

use gpui::{App, KeyBinding, actions};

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
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-v", ToggleCamera, None),
        KeyBinding::new("f", ToggleFullScreen, Some(CALL_CONTEXT)),
        KeyBinding::new("f", ToggleFullScreen, Some(popout::POP_OUT_CONTEXT)),
    ]);
}
