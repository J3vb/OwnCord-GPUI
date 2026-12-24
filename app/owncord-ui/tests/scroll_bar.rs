//! The bar of a list that is longer than its room (design UI-176).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use gpui::{
    AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement, Modifiers,
    MouseButton, ParentElement as _, Pixels, Render, ScrollHandle, StatefulInteractiveElement as _,
    Styled as _, TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use owncord_ui::scroll_bar::{Bar, WithBar as _};

/// A heading, a list of rows of 40 px and a foot, in 200 x 300.
struct Page {
    rows: usize,
    at_most: Option<Pixels>,
    scroll: ScrollHandle,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = div()
            .id("list")
            .debug_selector(|| "list".into())
            .overflow_y_scroll()
            .p(px(10.))
            .children((0..self.rows).map(|i| {
                owncord_ui::pressable(div().id(i), cx)
                    .debug_selector(move || format!("row-{i}"))
                    .h(px(40.))
                    .flex_none()
            }));
        let list = match self.at_most {
            Some(most) => list.max_h(most),
            None => list.flex_1().min_h_0(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().h(px(30.)).flex_none())
            .child(list.with_bar_of(&self.scroll, Bar::List))
            .child(
                div()
                    .debug_selector(|| "foot".into())
                    .h(px(20.))
                    .flex_none(),
            )
    }
}

fn open(
    cx: &mut TestAppContext,
    rows: usize,
    at_most: Option<Pixels>,
) -> (Entity<Page>, VisualTestContext) {
    owncord_ui::testing::init(cx);
    let (page, _, vcx) = owncord_ui::testing::open_window(cx, size(px(200.), px(300.)), |_, cx| {
        cx.new(|_| Page {
            rows,
            at_most,
            scroll: ScrollHandle::new(),
        })
    });
    (page, vcx)
}

fn drag(vcx: &mut VisualTestContext, list: Bounds<Pixels>, from: f32, to: f32) {
    let at = |y: f32| point(list.right() - px(5.), list.top() + px(y));
    vcx.simulate_mouse_move(at(from), None, Modifiers::none());
    vcx.simulate_mouse_down(at(from), MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(at(to), MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_up(at(to), MouseButton::Left, Modifiers::none());
}

#[gpui::test]
fn dragging_the_bar_scrolls_a_long_list(cx: &mut TestAppContext) {
    let (page, mut vcx) = open(cx, 20, None);
    let list = vcx.debug_bounds("list").unwrap();
    assert_eq!((list.top(), list.size.height), (px(30.), px(250.)));
    let top = |vcx: &mut VisualTestContext| vcx.read_entity(&page, |p, _| -p.scroll.offset().y);
    drag(&mut vcx, list, 10., 60.);
    let half = top(&mut vcx);
    assert!(half > px(100.), "{half:?}");
    drag(&mut vcx, list, 60., 290.);
    // 20 rows and the space around them, less the room there is.
    assert_eq!(top(&mut vcx), px(820. - 250.));
}

#[gpui::test]
fn a_list_that_fits_has_no_bar_and_takes_no_more_room(cx: &mut TestAppContext) {
    let (page, mut vcx) = open(cx, 2, Some(px(150.)));
    let list = vcx.debug_bounds("list").unwrap();
    assert_eq!(list.size, size(px(200.), px(100.)));
    drag(&mut vcx, list, 10., 60.);
    assert_eq!(vcx.read_entity(&page, |p, _| p.scroll.offset().y), px(0.));
    // More rows than fit: it stops at its most, and the foot follows it.
    page.update(&mut vcx, |p, cx| {
        p.rows = 9;
        cx.notify();
    });
    vcx.run_until_parked();
    let list = vcx.debug_bounds("list").unwrap();
    assert_eq!(list.size, size(px(200.), px(150.)));
    assert_eq!(vcx.debug_bounds("foot").unwrap().top(), list.bottom());
}

/// Tab goes on to a row under the edge: the list scrolls to it, and back up
/// for one above.
#[gpui::test]
fn tab_brings_an_entry_into_view(cx: &mut TestAppContext) {
    let (_, mut vcx) = open(cx, 20, None);
    let seen = |vcx: &mut VisualTestContext, row: &'static str| {
        let list = vcx.debug_bounds("list").unwrap();
        let row = vcx.debug_bounds(row).unwrap();
        row.top() >= list.top() && row.bottom() <= list.bottom()
    };
    assert!(!seen(&mut vcx, "row-11"));
    for _ in 0..12 {
        vcx.simulate_keystrokes("tab");
        vcx.run_until_parked();
    }
    assert!(seen(&mut vcx, "row-11"));
    assert!(!seen(&mut vcx, "row-0"));
    for _ in 0..11 {
        vcx.simulate_keystrokes("shift-tab");
        vcx.run_until_parked();
    }
    assert!(seen(&mut vcx, "row-0"));
}
