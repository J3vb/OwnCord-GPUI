//! Menus: one higher than the window, and one whose row moves.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, Modifiers, MouseButton,
    ParentElement as _, Render, ScrollDelta, ScrollEvent, StatefulInteractiveElement as _,
    Styled as _, TestAppContext, Window, div, point, px, size,
};
use owncord_ui::kit::{IconName, MenuItem, context_menu};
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

/// Two rows with a menu each, under room that can grow.
struct Rows {
    above: f32,
    picked: Rc<Cell<usize>>,
}

impl Render for Rows {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let row = |n: usize| {
            let picked = Rc::clone(&self.picked);
            let row = div().id(n).h(px(30.)).w_full().focusable().tab_index(0);
            context_menu(row, move |_| {
                let picked = Rc::clone(&picked);
                vec![MenuItem::user(
                    UserText::new(format!("Row {n}")),
                    move |_, _| picked.set(n),
                )]
            })
        };
        div()
            .size_full()
            .child(div().h(px(self.above)))
            .child(row(1))
            .child(row(2))
    }
}

/// The Menu key opens the menu of what has the keyboard, as Shift+F10 does.
#[gpui::test]
fn the_menu_key_opens_the_menu(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let picked = Rc::new(Cell::new(0));
    let count = Rc::clone(&picked);
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(400.), px(300.)), move |_, cx| {
            cx.new(|_| Rows {
                above: 60.,
                picked: count,
            })
        });
    vcx.run_until_parked();
    vcx.simulate_keystrokes("tab tab menu down enter");
    vcx.run_until_parked();
    assert_eq!(picked.get(), 2);
}

/// Tab closes the menu and leaves the keyboard on the row it was opened from.
/// It does not walk on behind the open menu.
#[gpui::test]
fn tab_closes_the_menu(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let picked = Rc::new(Cell::new(0));
    let count = Rc::clone(&picked);
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(400.), px(300.)), move |_, cx| {
            cx.new(|_| Rows {
                above: 60.,
                picked: count,
            })
        });
    vcx.run_until_parked();
    for close in ["tab", "shift-tab"] {
        picked.set(0);
        vcx.simulate_keystrokes("tab tab menu");
        vcx.run_until_parked();
        vcx.simulate_keystrokes(close);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("down enter");
        vcx.run_until_parked();
        assert_eq!(picked.get(), 0, "{close}: the menu is closed");
        vcx.simulate_keystrokes("menu down enter");
        vcx.run_until_parked();
        assert_eq!(picked.get(), 2, "{close}: still on the second row");
    }
}

/// Its menu stays where it opened, for the row it was opened on, also when
/// the other row now lies there.
#[gpui::test]
fn a_menu_stays_open_when_its_row_moves(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let picked = Rc::new(Cell::new(0));
    let count = Rc::clone(&picked);
    let (rows, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(400.), px(300.)), move |_, cx| {
            cx.new(|_| Rows {
                above: 60.,
                picked: count,
            })
        });
    vcx.run_until_parked();
    let on_second = point(px(40.), px(105.));
    vcx.simulate_mouse_down(on_second, MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(on_second, MouseButton::Right, Modifiers::none());
    vcx.run_until_parked();

    for above in [90., 0.] {
        rows.update(&mut vcx, |rows, cx| {
            rows.above = above;
            cx.notify();
        });
        vcx.run_until_parked();
    }
    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    assert_eq!(picked.get(), 2);
}

/// One entry with an icon that is on, or off.
struct Choice(bool);

impl Render for Choice {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let on = self.0;
        context_menu(div().id("page").size_full(), move |_| {
            let entry = MenuItem::user(UserText::new("Mute"), |_, _| {});
            vec![entry.icon(IconName::BellOff).checked(on)]
        })
    }
}

/// An entry with an icon still shows that it is on.
#[gpui::test]
fn a_checked_entry_with_an_icon_shows_its_check(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    for on in [true, false] {
        let window = size(px(400.), px(240.));
        let (_, _, mut vcx) =
            owncord_ui::testing::open_window(cx, window, move |_, cx| cx.new(|_| Choice(on)));
        vcx.run_until_parked();
        let at = point(px(40.), px(40.));
        vcx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        vcx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(vcx.debug_bounds("menu-check").is_some(), on);
    }
}
