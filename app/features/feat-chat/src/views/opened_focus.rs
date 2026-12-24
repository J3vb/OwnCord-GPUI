//! Where the keyboard goes when a conversation opens.

use gpui::{App, Entity, FocusHandle, Window};
use owncord_ui::OverlayHost;
use owncord_viewmodel::ViewModels;

use super::upload_tray::UploadTray;

/// Focuses the message box of a conversation that opened, or the voice message
/// in its place. It may open by
/// itself (the one shown was deleted): while the settings window or a dialog
/// covers it, what the user types there stays there, and the box gets the
/// focus when the dialogs close.
pub(super) fn focus_opened(
    tray: &Entity<UploadTray>,
    models: &Entity<ViewModels>,
    overlay: &Entity<OverlayHost>,
    window: &mut Window,
    cx: &mut App,
) {
    if !covered(models, overlay, cx) {
        tray.update(cx, |t, cx| t.focus_box(window, cx));
        return;
    }
    let focus = tray.read(cx).box_focus(cx);
    overlay.update(cx, |o, _| o.back_to(focus));
}

/// The same with `shell`, the focus of the whole window, for a channel
/// without a message box.
pub(super) fn focus_shell(
    shell: &FocusHandle,
    models: &Entity<ViewModels>,
    overlay: &Entity<OverlayHost>,
    window: &mut Window,
    cx: &mut App,
) {
    if covered(models, overlay, cx) {
        overlay.update(cx, |o, _| o.back_to(shell.clone()));
    } else {
        window.focus(shell, cx);
    }
}

/// Whether the settings window or a dialog lies over the shell.
fn covered(models: &Entity<ViewModels>, overlay: &Entity<OverlayHost>, cx: &App) -> bool {
    models.read(cx).navigator.read(cx).settings().is_some() || overlay.read(cx).depth() > 0
}
