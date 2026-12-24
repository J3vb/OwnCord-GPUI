//! The unread count on the taskbar button.

use gpui::App;
use owncord_client::platform::{APP_ID, BadgeUpdate, NativeWindow, TaskbarBadge};

use crate::desktop::running;
use crate::desktop::tray;
use crate::window::main::{main_window, native};

/// The taskbar badge, beside the tray's count.
struct Taskbar(TaskbarBadge);

impl gpui::Global for Taskbar {}

/// Gives the taskbar button a badge from now on.
pub(super) fn start(cx: &mut App) {
    cx.set_global(Taskbar(TaskbarBadge::new(APP_ID)));
}

/// Shows the current unread count on the taskbar. Runs when the count
/// changes and when the main window opens. The OS call never blocks the
/// UI thread.
pub fn push_badge(cx: &mut App) {
    let window =
        main_window(cx).and_then(|w| w.update(cx, |_, window, _| native(window)).ok().flatten());
    push_badge_on(window, cx);
}

/// [`push_badge`] from inside a callback of the main window, which cannot
/// be reached through its handle there: when it is activated (Windows drops
/// the overlay when the taskbar button is made again).
pub fn push_badge_from(window: &gpui::Window, cx: &mut App) {
    push_badge_on(native(window), cx);
}

fn push_badge_on(window: Option<NativeWindow>, cx: &mut App) {
    if !running(cx) {
        return;
    }
    let Some((count, description)) = tray::unread(cx) else {
        return;
    };
    let Some(update) = cx
        .try_global::<Taskbar>()
        .map(|t| t.0.show(count, window, &description))
    else {
        return;
    };
    match update {
        BadgeUpdate::Done => {}
        #[cfg(target_os = "linux")]
        BadgeUpdate::Later(work) => {
            let task = owncord_bridge::spawn_tokio(cx, work);
            cx.spawn(async move |_| {
                let _ = task.await;
            })
            .detach();
        }
    }
}
