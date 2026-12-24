//! The lasting notice while a saved file can't be written.

use gpui::{App, Task};
use owncord_ui::{Key, Text, Toast, ToastKind, dismiss_toast};
use tokio::sync::watch;

/// Shows the notice while `unsaved` says so and closes it once everything is
/// on disk.
pub(crate) fn follow(mut unsaved: watch::Receiver<bool>, cx: &mut App) -> Task<()> {
    cx.spawn(async move |cx| {
        let mut shown = None;
        loop {
            let failing = *unsaved.borrow_and_update();
            cx.update(|cx| match (failing, shown) {
                (true, None) => {
                    let toast = Toast::new(ToastKind::Warning, Text::new(Key::SaveFailing));
                    shown = Some(toast.sticky().across_servers().show(cx));
                }
                (false, Some(id)) => {
                    dismiss_toast(id, cx);
                    shown = None;
                }
                (true, Some(_)) | (false, None) => {}
            });
            if unsaved.changed().await.is_err() {
                return;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use owncord_ui::toast;

    use super::*;

    /// Another server is shown while saving still fails: the notice stays,
    /// until everything is on disk.
    #[gpui::test]
    fn the_notice_outlasts_the_server_shown(cx: &mut TestAppContext) {
        owncord_ui::testing::init(cx);
        let (failing, unsaved) = watch::channel(true);
        let _task = cx.update(|cx| follow(unsaved, cx));
        cx.run_until_parked();
        cx.update(toast::clear);
        assert_eq!(cx.update(|cx| toast::shown(cx).len()), 1);
        failing.send(false).unwrap();
        cx.run_until_parked();
        assert!(cx.update(|cx| toast::shown(cx)).is_empty());
    }
}
