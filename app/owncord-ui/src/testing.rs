//! Test helpers for feature crates (behind `test-support`): a window whose
//! root hosts the kit's layers, as in the app.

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
