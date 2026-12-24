//! The lasting notice while saved files can't be written.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{App, Task};
use owncord_ui::toast::ToastId;
use owncord_ui::{Key, Text, Toast, ToastKind, dismiss_toast};
use tokio::sync::watch;

/// What the notice is about: the places in the list that say so now.
#[derive(Default)]
struct Notice {
    failing: BTreeSet<usize>,
    shown: Option<ToastId>,
}

impl Notice {
    fn says(&mut self, at: usize, failing: bool, cx: &mut App) {
        if failing {
            self.failing.insert(at);
        } else {
            self.failing.remove(&at);
        }
        match (self.failing.is_empty(), self.shown) {
            (false, None) => {
                let toast = Toast::new(ToastKind::Warning, Text::new(Key::SaveFailing));
                self.shown = Some(toast.sticky().show(cx));
            }
            (true, Some(id)) => {
                dismiss_toast(id, cx);
                self.shown = None;
            }
            (false, Some(_)) | (true, None) => {}
        }
    }
}

/// Shows the notice while any of `unsaved` says so and closes it once
/// everything is on disk.
pub(crate) fn follow(unsaved: Vec<watch::Receiver<bool>>, cx: &mut App) -> Vec<Task<()>> {
    let notice = Rc::new(RefCell::new(Notice::default()));
    (unsaved.into_iter().enumerate())
        .map(|(at, mut unsaved)| {
            let notice = Rc::clone(&notice);
            cx.spawn(async move |cx| {
                loop {
                    let failing = *unsaved.borrow_and_update();
                    cx.update(|cx| notice.borrow_mut().says(at, failing, cx));
                    if unsaved.changed().await.is_err() {
                        return;
                    }
                }
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use owncord_ui::toast::{clear, shown};

    use super::*;

    /// The writer of the saved files and the unsent text each say when the
    /// disk refuses them. One notice stands for both: another server on
    /// screen leaves it, and it goes when both are written.
    #[gpui::test]
    fn one_notice_stays_until_everything_is_written(cx: &mut TestAppContext) {
        cx.update(owncord_ui::init);
        let (files, unsent) = (watch::Sender::new(false), watch::Sender::new(false));
        let _tasks = cx.update(|cx| follow(vec![files.subscribe(), unsent.subscribe()], cx));
        let notices = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            cx.update(|cx| {
                clear(cx);
                shown(cx).iter().map(|t| t.count).collect::<Vec<_>>()
            })
        };
        assert!(notices(cx).is_empty());
        unsent.send_replace(true);
        assert_eq!(notices(cx), [1]);
        files.send_replace(true);
        unsent.send_replace(false);
        assert_eq!(notices(cx), [1]);
        files.send_replace(false);
        assert!(notices(cx).is_empty());
    }
}
