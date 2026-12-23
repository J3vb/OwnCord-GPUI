//! Things that are not buttons of the kit, with the keyboard (D-496).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use gpui::{
    AppContext as _, Context, FocusHandle, InteractiveElement as _, IntoElement, Modifiers,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, TestAppContext,
    Window, div, px, size,
};
use owncord_ui::pressable;

struct Page {
    focus: FocusHandle,
    clicks: usize,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().track_focus(&self.focus).child(
            pressable(div().id("link"), cx)
                .debug_selector(|| "link".into())
                .size(px(20.))
                .on_click(cx.listener(|this, _, _, _| this.clicks += 1)),
        )
    }
}

/// Tab reaches it, and Enter and Space click it. A click with the mouse
/// leaves the focus where it was.
#[gpui::test]
fn enter_and_space_click_what_tab_reached(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let (page, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(200.), px(100.)), |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            cx.new(|_| Page { focus, clicks: 0 })
        });
    let at = vcx.debug_bounds("link").unwrap().center();
    vcx.simulate_click(at, Modifiers::none());
    assert_eq!(vcx.read_entity(&page, |p, _| p.clicks), 1);
    assert!(vcx.update(|w, cx| page.read(cx).focus.is_focused(w)));
    for key in ["tab", "enter", "space"] {
        vcx.simulate_keystrokes(key);
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        vcx.simulate_event(gpui::KeyUpEvent { keystroke });
    }
    assert_eq!(vcx.read_entity(&page, |p, _| p.clicks), 3);
}
