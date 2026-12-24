//! The lasting notices: a saved file can't be written, or did not load.

use feat_connect::SavedFileNotice;
use gpui::{App, Entity, Subscription, Task};
use owncord_ui::{Key, Text, Toast, ToastKind, dismiss_toast};
use owncord_viewmodel::ViewModels;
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
                    shown = Some(toast.sticky().show(cx));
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

/// Shows `files`, the saved files that did not load, once a server is open:
/// the sign-in screen names them, but a server that connects by itself leaves
/// that screen before anybody read it.
pub fn follow_unread(
    files: Vec<SavedFileNotice>,
    models: &Entity<ViewModels>,
    cx: &mut App,
) -> Subscription {
    let navigator = models.read(cx).navigator.clone();
    let mut files = Some(files);
    cx.observe(&navigator, move |navigator, cx| {
        if navigator.read(cx).session().is_none() {
            return;
        }
        for file in files.take().into_iter().flatten() {
            Toast::new(ToastKind::Warning, file.text())
                .sticky()
                .show(cx);
        }
    })
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use gpui::{AppContext as _, TestAppContext};
    use owncord_client::types::SessionId;
    use owncord_viewmodel::TimeZone;

    use super::*;

    #[gpui::test]
    fn a_file_that_did_not_load_is_named_once_a_server_is_open(cx: &mut TestAppContext) {
        let models = cx.update(|cx| {
            owncord_ui::init(cx);
            cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})))
        });
        let files = vec![SavedFileNotice::SettingsUnreadable(
            "/x/settings.json".into(),
        )];
        let _following = cx.update(|cx| follow_unread(files, &models, cx));
        let told = |cx: &mut TestAppContext| cx.update(|cx| owncord_ui::toast::shown(cx).len());
        let open = |cx: &mut TestAppContext, n| {
            models.update(cx, |m, cx| {
                m.navigator.update(cx, |nav, cx| {
                    nav.open_server(SessionId::new(n).unwrap());
                    cx.notify();
                });
            });
            cx.run_until_parked();
        };
        cx.run_until_parked();
        assert_eq!(told(cx), 0, "the sign-in screen has it");
        open(cx, 1);
        assert_eq!(told(cx), 1);
        open(cx, 2);
        assert_eq!(told(cx), 1, "once");
    }
}
