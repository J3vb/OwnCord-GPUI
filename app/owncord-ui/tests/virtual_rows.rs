//! The keyboard in lists that build only the rows in view.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use owncord_ui::{Button, ButtonKind, CappedRows, Key, RowFocus, Text, VirtualRows, pressable};

/// Rows of 40 px, two to an item, in a list of 200 px between two links.
#[derive(Default)]
struct Rows {
    keys: RowFocus,
    rows: VirtualRows<usize>,
    items: usize,
    /// The list has room for its padding only.
    flat: bool,
    draws: usize,
    built: Rc<Cell<usize>>,
    clicked: Rc<RefCell<Vec<u64>>>,
}

fn link(id: &'static str, cx: &App) -> impl IntoElement + use<> {
    pressable(div().id(id), cx).h(px(20.)).w_full()
}

impl Render for Rows {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.draws += 1;
        let (height, padding) = if self.flat { (8., 8.) } else { (200., 0.) };
        self.rows.sync_focusable((0..self.items).collect(), cx);
        self.keys.begin_in(self.rows.list());
        for item in 0..self.items {
            for row in [item * 2, item * 2 + 1] {
                self.keys.row_in(item, ("row", row as u64), cx);
            }
        }
        self.keys.end(None);
        let me = cx.entity();
        let list = self.rows.element(move |item, _, cx| {
            let this = me.read(cx);
            this.built.set(this.built.get() + 1);
            let rows = [item * 2, item * 2 + 1].map(|row| {
                let clicked = Rc::clone(&this.clicked);
                let row = row as u64;
                (this.keys.drawn_row(item, ("row", row), cx))
                    .on(div().id(("row", row)), cx)
                    .debug_selector(move || format!("row-{row}"))
                    .h(px(40.))
                    .on_click(move |_, _, _| clicked.borrow_mut().push(row))
            });
            div().w_full().children(rows).into_any_element()
        });
        div()
            .size_full()
            .child(link("before", cx))
            .child(
                div()
                    .relative()
                    .h(px(height))
                    .on_key_down(cx.listener(|this, ev, window, cx| {
                        if this.keys.on_key(ev, window, cx) {
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                    .child(list.size_full().pb(px(padding)))
                    .child(self.keys.entry()),
            )
            .child(link("after", cx))
    }
}

fn press(vcx: &mut VisualTestContext, keys: &'static str) {
    for key in keys.split(' ') {
        vcx.simulate_keystrokes(key);
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        vcx.simulate_event(gpui::KeyUpEvent { keystroke });
        vcx.run_until_parked();
    }
}

fn wheel(vcx: &mut VisualTestContext, by: f32) {
    vcx.simulate_event(gpui::ScrollEvent {
        position: point(px(50.), px(50.)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(by))),
        ..Default::default()
    });
    vcx.run_until_parked();
}

fn rows(cx: &mut TestAppContext, items: usize) -> (Entity<Rows>, VisualTestContext) {
    owncord_ui::testing::init(cx);
    let (rows, _, vcx) = owncord_ui::testing::open_window(cx, size(px(100.), px(240.)), |_, cx| {
        cx.new(|_| Rows {
            items,
            ..Rows::default()
        })
    });
    (rows, vcx)
}

/// Where the row stands in the list, which starts at 20.
fn top(vcx: &mut VisualTestContext, row: &'static str) -> Option<f32> {
    vcx.debug_bounds(row).map(|b| b.top().into())
}

#[gpui::test]
fn the_arrows_go_through_rows_that_were_not_built(cx: &mut TestAppContext) {
    let (page, mut vcx) = rows(cx, 100);
    assert!(vcx.debug_bounds("row-20").is_none());
    press(&mut vcx, "tab tab");
    for _ in 0..5 {
        press(&mut vcx, "down");
    }
    // Only as far as it takes to show the row.
    assert_eq!(top(&mut vcx, "row-5"), Some(180.));
    press(&mut vcx, "end");
    assert_eq!(top(&mut vcx, "row-199"), Some(180.));
    for _ in 0..5 {
        press(&mut vcx, "up");
    }
    assert_eq!(top(&mut vcx, "row-194"), Some(20.));
    press(&mut vcx, "enter home enter");
    assert_eq!(top(&mut vcx, "row-0"), Some(20.));
    let clicked = vcx.read_entity(&page, |p, _| p.clicked.take());
    assert_eq!(clicked, [194, 0]);
    // The draws of all this built what was in view, not a hundred each time.
    let built = vcx.read_entity(&page, |p, _| p.built.get());
    assert!(built < 600, "{built}");
}

/// The wheel takes the row with the keyboard out of view: its keys still
/// work, and Tab comes back to it.
#[gpui::test]
fn a_row_out_of_view_keeps_the_keyboard(cx: &mut TestAppContext) {
    let (page, mut vcx) = rows(cx, 100);
    press(&mut vcx, "tab tab down");
    wheel(&mut vcx, -2000.);
    assert_ne!(top(&mut vcx, "row-1"), Some(60.));
    press(&mut vcx, "enter");
    assert_eq!(vcx.read_entity(&page, |p, _| p.clicked.take()), [1]);
    press(&mut vcx, "tab");
    assert!(vcx.debug_bounds("row-1").is_none());
    press(&mut vcx, "shift-tab");
    assert_eq!(top(&mut vcx, "row-1"), Some(20.));
    press(&mut vcx, "down enter");
    assert_eq!(vcx.read_entity(&page, |p, _| p.clicked.take()), [2]);
}

/// A wheel turned far goes as far over rows that were never built.
#[gpui::test]
fn the_wheel_goes_far_over_rows_that_were_not_built(cx: &mut TestAppContext) {
    let (page, mut vcx) = rows(cx, 100);
    wheel(&mut vcx, -10.);
    wheel(&mut vcx, -4_000.);
    assert_eq!(top(&mut vcx, "row-101"), Some(50.));
    // Rows that come later count as well.
    page.update(&mut vcx, |p, cx| {
        p.items = 300;
        cx.notify();
    });
    vcx.run_until_parked();
    wheel(&mut vcx, -90_000.);
    assert_eq!(top(&mut vcx, "row-599"), Some(180.));
}

/// A list without room for a row does not go on looking for the one with the
/// keyboard, and shows it once there is room.
#[gpui::test]
fn a_list_without_room_is_left_alone(cx: &mut TestAppContext) {
    let (page, mut vcx) = rows(cx, 100);
    let flat = |flat: bool, vcx: &mut VisualTestContext| {
        page.update(vcx, |p, cx| {
            p.flat = flat;
            cx.notify();
        });
        vcx.run_until_parked();
    };
    flat(true, &mut vcx);
    let before = vcx.read_entity(&page, |p, _| p.draws);
    press(&mut vcx, "tab tab down");
    assert!(vcx.debug_bounds("row-1").is_none());
    let draws = vcx.read_entity(&page, |p, _| p.draws) - before;
    assert!(draws < 12, "{draws}");
    flat(false, &mut vcx);
    assert_eq!(top(&mut vcx, "row-1"), Some(60.));
}

/// Buttons in a box of at most 100 px.
#[derive(Default)]
struct Buttons {
    rows: CappedRows<usize>,
    scroll: ScrollHandle,
    count: usize,
    clicked: Rc<RefCell<Vec<usize>>>,
}

const BOX: f32 = 100.;
const ROW: f32 = 30.;

impl Buttons {
    fn row(clicked: &Rc<RefCell<Vec<usize>>>, ix: usize) -> AnyElement {
        let clicked = Rc::clone(clicked);
        div()
            .debug_selector(move || format!("button-{ix}"))
            .w_full()
            .h(px(ROW))
            .child(
                Button::new(
                    ("button", ix as u64),
                    ButtonKind::Secondary,
                    Text::new(Key::MemberUnban),
                )
                .small()
                .on_click(move |_, _| clicked.borrow_mut().push(ix)),
            )
            .into_any_element()
    }
}

impl Render for Buttons {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (count, clicked) = (self.count, Rc::clone(&self.clicked));
        if count == 0 {
            self.rows.none(&self.scroll, cx);
            return div();
        }
        let fill = count as f32 * ROW >= BOX;
        let rows = (self.rows).in_view(fill, || (0..count).collect(), &self.scroll, window, cx);
        let list = match rows {
            Some(rows) => {
                let list = rows.element(move |ix, _, _| Self::row(&clicked, ix));
                div().h(px(BOX)).child(list.size_full()).into_any_element()
            }
            None => div()
                .id("rows")
                .max_h(px(BOX))
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .children((0..count).map(|ix| Self::row(&clicked, ix)))
                .into_any_element(),
        };
        div()
            .size_full()
            .child(list)
            .child(link("after", cx).into_any_element())
    }
}

fn buttons(cx: &mut TestAppContext, count: usize) -> (Entity<Buttons>, VisualTestContext) {
    owncord_ui::testing::init(cx);
    let (page, _, vcx) = owncord_ui::testing::open_window(cx, size(px(200.), px(200.)), |_, cx| {
        cx.new(|_| Buttons {
            count,
            ..Buttons::default()
        })
    });
    (page, vcx)
}

/// Tab goes through the buttons of all rows, down and back, although only
/// those in view are there.
#[gpui::test]
fn tab_goes_through_the_buttons_of_every_row(cx: &mut TestAppContext) {
    let (page, mut vcx) = buttons(cx, 30);
    assert!(vcx.debug_bounds("button-20").is_none());
    for _ in 0..30 {
        press(&mut vcx, "tab enter");
    }
    let clicked = vcx.read_entity(&page, |p, _| p.clicked.take());
    assert_eq!(clicked, (0..30).collect::<Vec<_>>());
    for _ in 0..29 {
        press(&mut vcx, "shift-tab enter");
    }
    let clicked = vcx.read_entity(&page, |p, _| p.clicked.take());
    assert_eq!(clicked, (0..29).rev().collect::<Vec<_>>());
}

/// A box that fills up, or no longer does, leaves the reader where they were.
#[gpui::test]
fn a_box_that_fills_up_keeps_its_place(cx: &mut TestAppContext) {
    let (page, mut vcx) = buttons(cx, 3);
    let now_has = |vcx: &mut VisualTestContext, count| {
        page.update(vcx, |p, cx| {
            p.count = count;
            cx.notify();
        });
        vcx.run_until_parked();
    };
    // 90 px, with nothing to scroll.
    now_has(&mut vcx, 5);
    wheel(&mut vcx, -35.);
    assert_eq!(top(&mut vcx, "button-2"), Some(25.));
    now_has(&mut vcx, 4);
    // 120 px in 100: scrolled as far as it goes.
    assert_eq!(top(&mut vcx, "button-2"), Some(40.));
    now_has(&mut vcx, 3);
    assert_eq!(top(&mut vcx, "button-2"), Some(60.));
}

/// A box that was gone for want of rows starts at its first one.
#[gpui::test]
fn a_box_that_was_empty_starts_at_the_top(cx: &mut TestAppContext) {
    let (page, mut vcx) = buttons(cx, 30);
    let now_has = |vcx: &mut VisualTestContext, count| {
        page.update(vcx, |p, cx| {
            p.count = count;
            cx.notify();
        });
        vcx.run_until_parked();
    };
    for count in [5, 30] {
        wheel(&mut vcx, -45.);
        assert_eq!(top(&mut vcx, "button-3"), Some(45.));
        now_has(&mut vcx, 0);
        now_has(&mut vcx, count);
        assert_eq!(top(&mut vcx, "button-0"), Some(0.));
    }
}
