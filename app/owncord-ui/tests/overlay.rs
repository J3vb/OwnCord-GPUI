//! OverlayHost interaction: Escape and a scrim click dismiss a dismissable
//! overlay and call its handler; a non-dismissable one stays.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, TestAppContext,
    Window, div, px, size,
};
use owncord_ui::OverlayHost;

struct Shell {
    host: Entity<OverlayHost>,
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.host.clone())
    }
}

struct Card;

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(200.)).h(px(100.)).child("card")
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<OverlayHost>, gpui::VisualTestContext) {
    owncord_ui::testing::init(cx);
    let (shell, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(800.), px(600.)), |_, cx| {
            let host = cx.new(OverlayHost::new);
            cx.new(|_| Shell { host })
        });
    let host = vcx.read_entity(&shell, |s, _| s.host.clone());
    (host, vcx)
}

fn push(
    host: &Entity<OverlayHost>,
    dismissed: Option<Rc<Cell<u32>>>,
    vcx: &mut gpui::VisualTestContext,
) {
    vcx.update(|window, cx| {
        let card = cx.new(|_| Card).into();
        let on_dismiss = dismissed.map(|d| {
            Box::new(move |_: &mut Window, _: &mut gpui::App| d.set(d.get() + 1))
                as Box<dyn FnOnce(&mut Window, &mut gpui::App)>
        });
        host.update(cx, |h, cx| h.push(card, on_dismiss, window, cx));
    });
    vcx.run_until_parked();
}

#[gpui::test]
fn escape_dismisses_the_top_overlay(cx: &mut TestAppContext) {
    let (host, mut vcx) = open(cx);
    let dismissed = Rc::new(Cell::new(0));
    push(&host, Some(Rc::clone(&dismissed)), &mut vcx);
    push(&host, Some(Rc::clone(&dismissed)), &mut vcx);
    assert_eq!(vcx.read_entity(&host, |h, _| h.depth()), 2);

    vcx.simulate_keystrokes("escape");
    assert_eq!(vcx.read_entity(&host, |h, _| h.depth()), 1);
    assert_eq!(dismissed.get(), 1);
}

#[gpui::test]
fn a_scrim_click_dismisses_and_the_card_does_not(cx: &mut TestAppContext) {
    let (host, mut vcx) = open(cx);
    let dismissed = Rc::new(Cell::new(0));
    push(&host, Some(Rc::clone(&dismissed)), &mut vcx);

    // The card sits in the centre; a click on it is not a dismissal.
    vcx.simulate_click(gpui::point(px(400.), px(300.)), gpui::Modifiers::none());
    assert_eq!(vcx.read_entity(&host, |h, _| h.depth()), 1);

    vcx.simulate_click(gpui::point(px(10.), px(10.)), gpui::Modifiers::none());
    assert_eq!(vcx.read_entity(&host, |h, _| h.depth()), 0);
    assert_eq!(dismissed.get(), 1);
}

#[gpui::test]
fn an_overlay_without_a_dismiss_handler_stays(cx: &mut TestAppContext) {
    let (host, mut vcx) = open(cx);
    push(&host, None, &mut vcx);
    vcx.simulate_keystrokes("escape");
    vcx.simulate_click(gpui::point(px(10.), px(10.)), gpui::Modifiers::none());
    assert_eq!(vcx.read_entity(&host, |h, _| h.depth()), 1);
    vcx.update(|_, cx| host.update(cx, |h, cx| h.close_top(cx)));
    assert_eq!(vcx.read_entity(&host, |h, _| h.depth()), 0);
}

/// While a step runs in the top overlay, neither Escape nor a click beside
/// it closes it.
#[gpui::test]
fn a_held_overlay_stays_until_it_is_let_go(cx: &mut TestAppContext) {
    let (host, mut vcx) = open(cx);
    let dismissed = Rc::new(Cell::new(0));
    push(&host, Some(Rc::clone(&dismissed)), &mut vcx);
    vcx.update(|_, cx| host.update(cx, |h, _| h.hold(true)));
    vcx.simulate_keystrokes("escape");
    vcx.simulate_click(gpui::point(px(10.), px(10.)), gpui::Modifiers::none());
    assert_eq!(vcx.read_entity(&host, |h, _| h.depth()), 1);
    vcx.update(|_, cx| host.update(cx, |h, _| h.hold(false)));
    vcx.simulate_keystrokes("escape");
    assert_eq!(vcx.read_entity(&host, |h, _| h.depth()), 0);
    assert_eq!(dismissed.get(), 1);
}

#[gpui::test]
fn close_view_closes_that_overlay_only(cx: &mut TestAppContext) {
    let (host, mut vcx) = open(cx);
    let dismissed = Rc::new(Cell::new(0));
    let first = vcx.update(|window, cx| {
        let card = cx.new(|_| Card);
        let id = card.entity_id();
        let on_dismiss = {
            let d = Rc::clone(&dismissed);
            Box::new(move |_: &mut Window, _: &mut gpui::App| d.set(d.get() + 1))
                as Box<dyn FnOnce(&mut Window, &mut gpui::App)>
        };
        host.update(cx, |h, cx| {
            h.push(card.into(), Some(on_dismiss), window, cx)
        });
        id
    });
    push(&host, None, &mut vcx);
    let closed = vcx.update(|_, cx| host.update(cx, |h, cx| h.close_view(first, cx)));
    assert!(closed);
    assert_eq!(
        vcx.read_entity(&host, |h, _| h.depth()),
        1,
        "the other stays"
    );
    assert_eq!(dismissed.get(), 0, "no dismiss handler");
    let again = vcx.update(|_, cx| host.update(cx, |h, cx| h.close_view(first, cx)));
    assert!(!again);
}

struct Stops(Vec<FocusHandle>);

impl Stops {
    fn new(cx: &mut gpui::App) -> Self {
        Self((0..2).map(|_| cx.focus_handle().tab_stop(true)).collect())
    }
}

impl Render for Stops {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().children(
            self.0
                .iter()
                .map(|f| div().w(px(50.)).h(px(20.)).track_focus(f)),
        )
    }
}

struct Page {
    behind: Entity<Stops>,
    host: Entity<OverlayHost>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(self.behind.clone())
            .child(self.host.clone())
    }
}

#[gpui::test]
fn tab_stays_in_the_dialog(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let (page, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(800.), px(600.)), |_, cx| {
            let behind = cx.new(|cx| Stops::new(cx));
            let host = cx.new(OverlayHost::new);
            cx.new(|_| Page { behind, host })
        });
    let (behind, host) = vcx.read_entity(&page, |p, _| (p.behind.clone(), p.host.clone()));
    let dialog = vcx.update(|window, cx| {
        let dialog = cx.new(|cx| Stops::new(cx));
        host.update(cx, |h, cx| h.push(dialog.clone().into(), None, window, cx));
        dialog
    });
    vcx.run_until_parked();

    let behind = vcx.read_entity(&behind, |s, _| s.0.clone());
    let inside = vcx.read_entity(&dialog, |s, _| s.0.clone());
    for key in ["tab", "tab", "tab", "shift-tab", "shift-tab", "shift-tab"] {
        vcx.simulate_keystrokes(key);
        vcx.run_until_parked();
        vcx.update(|window, _| {
            assert!(
                inside.iter().any(|f| f.is_focused(window)),
                "{key} left the dialog"
            );
            assert!(!behind.iter().any(|f| f.is_focused(window)));
        });
    }
}

/// Closing the dialog under another one leaves the top one, and its way out
/// then returns the focus to where the closed one would have.
#[gpui::test]
fn closing_from_under_passes_the_way_back_on(cx: &mut TestAppContext) {
    let (host, mut vcx) = open(cx);
    let behind = vcx.update(|window, cx| {
        let behind = cx.focus_handle();
        window.focus(&behind, cx);
        behind
    });
    let (first, second) = vcx.update(|window, cx| {
        let first = cx.new(|cx| Stops::new(cx));
        let second = cx.new(|cx| Stops::new(cx));
        host.update(cx, |h, cx| {
            h.push(first.clone().into(), None, window, cx);
        });
        window.focus(&first.read(cx).0[0].clone(), cx);
        host.update(cx, |h, cx| {
            let stays = Box::new(|_: &mut Window, _: &mut gpui::App| {});
            h.push(second.clone().into(), Some(stays), window, cx);
        });
        (first, second)
    });
    vcx.run_until_parked();
    let closed =
        vcx.update(|window, cx| host.update(cx, |h, cx| h.close(first.entity_id(), window, cx)));
    assert!(closed);
    assert_eq!(vcx.read_entity(&host, |h, _| h.depth()), 1);
    assert!(
        !vcx.update(|window, _| behind.is_focused(window)),
        "the dialog on top keeps the keys"
    );
    vcx.simulate_keystrokes("escape");
    assert_eq!(vcx.read_entity(&host, |h, _| h.depth()), 0);
    assert!(vcx.update(|window, _| behind.is_focused(window)));
    drop(second);
}

/// Something that shows a tooltip and counts how often it did.
struct Tipped(Rc<Cell<u32>>);

impl Render for Tipped {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let shown = Rc::clone(&self.0);
        div().id("tipped").size_full().tooltip(move |_, cx| {
            shown.set(shown.get() + 1);
            cx.new(|_| Card).into()
        })
    }
}

/// A press before a tooltip shows ends the wait for it: what the press
/// opens would lie under it (G-841).
#[gpui::test]
fn a_press_ends_the_wait_for_a_tooltip(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let shown = Rc::new(Cell::new(0));
    let count = Rc::clone(&shown);
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(800.), px(600.)), move |_, cx| {
            cx.new(|_| Tipped(count))
        });
    let at = gpui::point(px(400.), px(300.));
    let wait = |vcx: &mut gpui::VisualTestContext, ms| {
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        vcx.run_until_parked();
    };
    vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    wait(&mut vcx, 200);
    vcx.simulate_click(at, gpui::Modifiers::none());
    wait(&mut vcx, 2000);
    assert_eq!(shown.get(), 0);

    vcx.simulate_mouse_move(
        at + gpui::point(px(5.), px(0.)),
        None,
        gpui::Modifiers::none(),
    );
    wait(&mut vcx, 2000);
    assert_eq!(shown.get(), 1, "pointing at it again shows it");
}

/// Counts the presses it takes, with the overlay host over it.
struct Behind {
    host: Entity<OverlayHost>,
    pressed: Rc<Cell<u32>>,
}

impl Render for Behind {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (left, right) = (Rc::clone(&self.pressed), Rc::clone(&self.pressed));
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("behind")
                    .size_full()
                    .on_click(move |_, _, _| left.set(left.get() + 1))
                    .on_mouse_down(gpui::MouseButton::Right, move |_, _, _| {
                        right.set(right.get() + 1);
                    }),
            )
            .child(self.host.clone())
    }
}

/// A click beside a dialog closes it and does nothing else: not what lies
/// there, and no menu on a right click.
#[gpui::test]
fn a_click_beside_a_dialog_stays_with_the_dialog(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let pressed = Rc::new(Cell::new(0));
    let count = Rc::clone(&pressed);
    let (shell, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(800.), px(600.)), move |_, cx| {
            let host = cx.new(OverlayHost::new);
            cx.new(|_| Behind {
                host,
                pressed: count,
            })
        });
    let host = vcx.read_entity(&shell, |s, _| s.host.clone());
    push(&host, Some(Rc::new(Cell::new(0))), &mut vcx);
    let beside = gpui::point(px(10.), px(10.));
    vcx.simulate_mouse_down(beside, gpui::MouseButton::Right, gpui::Modifiers::none());
    vcx.simulate_mouse_up(beside, gpui::MouseButton::Right, gpui::Modifiers::none());
    assert_eq!(vcx.read_entity(&host, |h, _| h.depth()), 1);
    vcx.simulate_click(beside, gpui::Modifiers::none());
    assert_eq!(vcx.read_entity(&host, |h, _| h.depth()), 0);
    assert_eq!(pressed.get(), 0);
    vcx.simulate_click(beside, gpui::Modifiers::none());
    assert_eq!(pressed.get(), 1, "with the dialog gone it takes the click");
}

/// Wider and higher than the test window, with a button at the very end.
struct Large(FocusHandle, FocusHandle);

impl Render for Large {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let stop = |id: &'static str, focus: &FocusHandle| {
            owncord_ui::kit::Button::new(
                id,
                owncord_ui::kit::ButtonKind::Primary,
                owncord_ui::text::Text::new(owncord_ui::text::Key::Close),
            )
            .track_focus(focus)
        };
        div()
            .debug_selector(|| "large".into())
            .w(px(1000.))
            .max_w_full()
            .child(stop("first", &self.0))
            .child(div().h(px(900.)))
            .child(
                div()
                    .debug_selector(|| "last".into())
                    .child(stop("last", &self.1)),
            )
    }
}

/// A dialog larger than the window is as wide as the window, scrolls, and
/// Tab brings the button it moves to into view.
#[gpui::test]
fn a_dialog_larger_than_the_window_can_be_reached(cx: &mut TestAppContext) {
    let (host, mut vcx) = open(cx);
    let first = vcx.update(|window, cx| {
        let (first, last) = (cx.focus_handle(), cx.focus_handle());
        let view = cx.new(|_| Large(first.clone(), last)).into();
        host.update(cx, |h, cx| h.push(view, None, window, cx));
        window.focus(&first, cx);
        first
    });
    vcx.run_until_parked();
    let large = vcx.debug_bounds("large").unwrap();
    assert_eq!((large.left(), large.right()), (px(0.), px(800.)));
    assert_eq!(large.top(), px(0.), "it starts at its top");
    assert!(vcx.debug_bounds("last").unwrap().top() > px(600.));

    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert!(!vcx.update(|window, _| first.is_focused(window)));
    assert!(vcx.debug_bounds("last").unwrap().bottom() <= px(600.));
}

/// A confirm dialog closes itself and not the dialog that was put over it,
/// and confirms once.
#[gpui::test]
fn a_confirm_dialog_closes_only_itself(cx: &mut TestAppContext) {
    use owncord_ui::Question;
    use owncord_ui::text::{Key, Text};
    let (host, mut vcx) = open(cx);
    let confirmed = Rc::new(Cell::new(0));
    let count = Rc::clone(&confirmed);
    let press = vcx.update(|window, cx| {
        let again = host.downgrade();
        let dialog = owncord_ui::ConfirmDialog::ask(
            &host,
            "ask",
            Question {
                title: Text::new(Key::Close),
                lines: Vec::new(),
                confirm: Text::new(Key::Close),
            },
            owncord_ui::kit::ButtonKind::Danger,
            move |window, cx| {
                count.set(count.get() + 1);
                let next = cx.new(|_| Card).into();
                again
                    .update(cx, |h, cx| h.push(next, None, window, cx))
                    .unwrap();
            },
            window,
            cx,
        );
        dialog.read(cx).confirm_handler()
    });
    vcx.update(|window, cx| press(window, cx));
    vcx.update(|window, cx| press(window, cx));
    assert_eq!(confirmed.get(), 1);
    assert_eq!(
        vcx.read_entity(&host, |h, _| h.depth()),
        1,
        "the dialog it opened is still there"
    );
}
