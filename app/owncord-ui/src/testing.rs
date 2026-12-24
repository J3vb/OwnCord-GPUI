//! Test helpers for feature crates (behind `test-support`): a window whose
//! root hosts the kit's layers, as in the app.

use std::time::Duration;

use gpui::{
    App, Entity, Pixels, Render, Size, TestAppContext, VisualTestContext, Window, WindowHandle,
};

use crate::kit::Root;

/// Initialises the UI layer in a test app.
pub fn init(cx: &mut TestAppContext) {
    cx.update(crate::init);
}

/// Opens a test window of `size` with `build`'s view inside a kit root, and
/// returns the view and a visual context for it.
pub fn open_window<V: Render>(
    cx: &mut TestAppContext,
    size: Size<Pixels>,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (Entity<V>, WindowHandle<Root>, VisualTestContext) {
    let mut content = None;
    let handle = cx.open_window(size, |window, cx| {
        let view = build(window, cx);
        content = Some(view.clone());
        Root::new(view, window, cx)
    });
    let vcx = VisualTestContext::from_window(handle.into(), cx);
    #[expect(
        clippy::expect_used,
        reason = "the window ran its builder synchronously"
    )]
    let view = content.expect("the window ran its builder");
    (view, handle, vcx)
}

/// Runs `turn`, which opens something and closes it again, and fails when the
/// second and third time leave more views than there were. The first time makes
/// what stays on purpose. It counts only in a build with `GPUI_LEAK_DETECTION`
/// set, as in CI (D-555).
pub fn leaves_nothing_behind(cx: &mut TestAppContext, mut turn: impl FnMut(&mut TestAppContext)) {
    // Long enough for what fades out and for what waits before it saves.
    let mut after_a_turn = || {
        turn(cx);
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(10));
        cx.run_until_parked();
        cx.update(|cx| cx.alive_entities())
    };
    let before = after_a_turn();
    after_a_turn();
    let mut more = after_a_turn();
    more.retain(|name, count| *count > before.get(name).copied().unwrap_or(0));
    assert!(more.is_empty(), "left behind: {more:#?}, of {before:#?}");
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use gpui::AppContext as _;

    use super::*;

    struct Held(Option<Entity<Held>>);

    /// Views that hold each other stay for as long as the app runs.
    #[gpui::test]
    fn views_that_hold_each_other_are_found(cx: &mut TestAppContext) {
        let _first = cx.new(|_| Held(None));
        let alive = cx.update(|cx| cx.alive_entities());
        let detects = Some(()).filter(|()| !alive.is_empty());
        if owncord_testutil::needs("build with GPUI_LEAK_DETECTION", detects).is_none() {
            return;
        }
        let found = catch_unwind(AssertUnwindSafe(|| {
            leaves_nothing_behind(cx, |cx| {
                let one = cx.new(|_| Held(None));
                let two = cx.new(|_| Held(Some(one.clone())));
                one.update(cx, |one, _| one.0 = Some(two));
            });
        }));
        assert!(found.is_err());
    }
}
