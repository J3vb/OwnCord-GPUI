//! The lasting notice while a saved file can't be written.

use gpui::{App, Task};
use owncord_ui::{Key, Text, Toast, ToastKind, dismiss_toast};
use tokio::sync::watch;

/// Shows the notice while `unsaved` says so and closes it once everything is
/// on disk.
pub(crate) fn follow(mut unsaved: watch::Receiver<bool>, cx: &mut App) -> Task<()> {
    // One may be unsaved already.
    unsaved.mark_changed();
    let mut shown = None;
    owncord_bridge::follow(unsaved, cx, move |failing, cx| match (failing, shown) {
        (true, None) => {
            let toast = Toast::new(ToastKind::Warning, Text::new(Key::SaveFailing));
            shown = Some(toast.sticky().show(cx));
        }
        (false, Some(id)) => {
            dismiss_toast(id, cx);
            shown = None;
        }
        (true, Some(_)) | (false, None) => {}
    })
}
