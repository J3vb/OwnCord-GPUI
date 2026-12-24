//! Where the keyboard goes when a conversation opens.

use gpui::{App, Entity, Window};
use owncord_ui::{ComposerEditor, OverlayHost};
use owncord_viewmodel::ViewModels;

/// Focuses the message box of a conversation that opened. It may open by
/// itself (the one shown was deleted): while the settings window or a dialog
/// covers it, what the user types there stays there, and the box gets the
/// focus when the dialogs close.
pub(super) fn focus_opened(
    message_box: &ComposerEditor,
    models: &Entity<ViewModels>,
    overlay: &Entity<OverlayHost>,
    window: &mut Window,
    cx: &mut App,
) {
    let settings = models.read(cx).navigator.read(cx).settings().is_some();
    if !settings && overlay.read(cx).depth() == 0 {
        message_box.focus(window, cx);
        return;
    }
    let focus = message_box.focus_handle(cx);
    overlay.update(cx, |o, _| o.back_to(focus));
}
