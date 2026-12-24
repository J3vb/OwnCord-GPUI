//! A menu in a window that is lower than the menu.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, Modifiers, MouseButton, Render,
    ScrollDelta, ScrollEvent, Styled as _, TestAppContext, Window, div, point, px, size,
};
use owncord_ui::kit::{MenuItem, context_menu};
use owncord_ui::text::UserText;

const ITEMS: usize = 14;

struct Page(Rc<Cell<usize>>);

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let picked = Rc::clone(&self.0);
        context_menu(div().id("page").size_full(), move |_| {
            (1..=ITEMS)
                .map(|n| {
                    let picked = Rc::clone(&picked);
                    MenuItem::user(UserText::new(format!("Row {n}")), move |_, _| picked.set(n))
                })
                .collect()
        })
    }
}

/// Its last row can be scrolled to and clicked.
#[gpui::test]
fn a_menu_higher_than_the_window_scrolls(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let picked = Rc::new(Cell::new(0));
    let count = Rc::clone(&picked);
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(400.), px(240.)), move |_, cx| {
            cx.new(|_| Page(count))
        });
    vcx.run_until_parked();
    let at = point(px(40.), px(120.));
    vcx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    vcx.run_until_parked();
    let inside = point(px(80.), px(120.));
    vcx.simulate_event(ScrollEvent {
        position: inside,
        delta: ScrollDelta::Pixels(point(px(0.), px(-2000.))),
        ..Default::default()
    });
    vcx.run_until_parked();
    vcx.simulate_click(point(px(80.), px(240. - 8. - 16.)), Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(picked.get(), ITEMS);
}
