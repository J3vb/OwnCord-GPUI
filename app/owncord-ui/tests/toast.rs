//! Toasts on screen (UI-35): how they stack, repeat, wait for the user and
//! leave, and where they sit.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement, Modifiers,
    MouseExitEvent, ParentElement as _, Pixels, Render, Styled as _, TestAppContext,
    VisualTestContext, Window, div, point, px, size,
};
use owncord_ui::toast::{self, DEFAULT_DURATION, MAX_TOASTS, Toasts};
use owncord_ui::{Key, Text, TextField, Toast, ToastKind};

/// A window as the app draws it: a bottom bar, the DM popup, the toasts last.
struct Shell {
    /// A card in the corner over the bar.
    card: bool,
    bar: bool,
    /// The DM popup's width, while it is open.
    popup: Option<Pixels>,
    field: TextField,
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .child(self.field.render("field".into()))
            // Drawn before the bar: the order does not count.
            .children(self.card.then(|| {
                div()
                    .debug_selector(|| "card".into())
                    .absolute()
                    .right(px(16.))
                    .bottom(px(88.))
                    .size(px(150.))
                    .child(toast::above_here())
            }))
            .children(self.bar.then(|| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(50.))
                    .child(toast::above_here())
            }))
            .children(self.popup.map(|width| {
                div()
                    .debug_selector(|| "popup".into())
                    .absolute()
                    .right(px(10.))
                    .bottom(px(50.))
                    .w(width)
                    .h(px(400.))
                    .child(toast::beside_here())
            }))
            .children(Toasts::global(cx))
    }
}

struct Rig {
    shell: Entity<Shell>,
    vcx: VisualTestContext,
}

impl Rig {
    fn new(cx: &mut TestAppContext) -> Self {
        owncord_ui::testing::init(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (shell, _, vcx) =
            owncord_ui::testing::open_window(cx, size(px(1000.), px(700.)), |window, cx| {
                let field = TextField::new(Text::new(Key::Close), false, window, cx);
                cx.new(|_| Shell {
                    card: false,
                    bar: true,
                    popup: None,
                    field,
                })
            });
        vcx.run_until_parked();
        Self { shell, vcx }
    }

    fn show(&mut self, toast: Toast) -> toast::ToastId {
        let id = self.vcx.update(|_, cx| toast.show(cx));
        self.vcx.run_until_parked();
        id
    }

    fn info(&mut self, name: &str) {
        self.show(Toast::new(ToastKind::Info, message(name)));
    }

    /// What shows: each toast's message and count, oldest first.
    fn shown(&mut self) -> Vec<(String, u32)> {
        self.vcx
            .update(|_, cx| toast::shown(cx))
            .into_iter()
            .map(|s| (s.message, s.count))
            .collect()
    }

    fn wait(&mut self, time: Duration) {
        self.vcx.executor().advance_clock(time);
        self.vcx.run_until_parked();
    }

    fn bounds(&mut self, selector: &'static str) -> Option<Bounds<Pixels>> {
        self.vcx.debug_bounds(selector)
    }

    fn draw(&mut self, bar: bool, popup: Option<Pixels>) {
        let shell = self.shell.clone();
        self.vcx.update(|_, cx| {
            shell.update(cx, |s, cx| {
                (s.bar, s.popup) = (bar, popup);
                cx.notify();
            })
        });
        self.vcx.run_until_parked();
    }

    fn move_to(&mut self, at: gpui::Point<Pixels>) {
        self.vcx.simulate_mouse_move(at, None, Modifiers::default());
        self.vcx.run_until_parked();
    }

    fn click(&mut self, selector: &'static str) {
        let at = self.bounds(selector).expect("drawn").center();
        self.vcx.simulate_click(at, Modifiers::default());
        self.vcx.run_until_parked();
    }

    fn field_focused(&mut self) -> bool {
        let shell = self.shell.clone();
        self.vcx
            .update(|window, cx| shell.read(cx).field.is_focused(window, cx))
    }
}

/// A message with `name` in it ("{ms} ms").
fn message(name: &str) -> Text {
    Text::new(Key::VoicePing).arg("ms", name.to_owned())
}

fn says(names: &[&str]) -> Vec<(String, u32)> {
    names.iter().map(|n| (format!("{n} ms"), 1)).collect()
}

const SECOND: Duration = Duration::from_secs(1);

#[gpui::test]
fn a_toast_leaves_by_itself_and_an_error_stays_until_closed(cx: &mut TestAppContext) {
    let mut r = Rig::new(cx);
    r.info("a");
    r.show(Toast::new(ToastKind::Error, message("b")));
    assert_eq!(r.shown(), says(&["a", "b"]));

    r.wait(DEFAULT_DURATION - SECOND);
    assert_eq!(r.shown(), says(&["a", "b"]));
    r.wait(SECOND);
    assert_eq!(r.shown(), says(&["b"]));

    r.wait(DEFAULT_DURATION * 100);
    assert_eq!(r.shown(), says(&["b"]));
    r.click("toast-close");
    assert!(r.shown().is_empty());
    r.wait(SECOND);
    assert!(r.bounds("toast").is_none(), "faded out");
}

/// Edge case: the same failure many times, then a full stack.
#[gpui::test]
fn repeats_count_up_and_a_full_stack_keeps_what_must_stay(cx: &mut TestAppContext) {
    let mut r = Rig::new(cx);
    r.info("a");
    r.wait(DEFAULT_DURATION - SECOND);
    r.info("a");
    assert_eq!(r.shown(), [("a ms".into(), 2)]);
    assert!(r.bounds("toast-count").is_some());
    r.wait(DEFAULT_DURATION - SECOND);
    assert_eq!(r.shown().len(), 1, "a repeat gets the full time again");
    // The same words of another kind are another toast.
    r.show(Toast::new(ToastKind::Error, message("a")));
    assert_eq!(r.shown().len(), 2);

    for n in ["b", "c", "d", "e"] {
        r.show(Toast::new(ToastKind::Error, message(n)));
    }
    // The one that would leave by itself gave way.
    assert_eq!(r.shown(), says(&["a", "b", "c", "d", "e"]));
    assert_eq!(r.shown().len(), MAX_TOASTS);
    r.info("news");
    assert_eq!(r.shown(), says(&["a", "b", "c", "d", "e"]));
    r.show(Toast::new(ToastKind::Error, message("f")));
    assert_eq!(r.shown(), says(&["b", "c", "d", "e", "f"]));
}

#[gpui::test]
fn the_pointer_over_a_toast_holds_it(cx: &mut TestAppContext) {
    let mut r = Rig::new(cx);
    r.info("a");
    let at = r.bounds("toast").unwrap().center();
    r.wait(DEFAULT_DURATION - SECOND);
    r.move_to(at);
    r.wait(DEFAULT_DURATION * 10);
    assert_eq!(r.shown(), says(&["a"]));
    // Writing goes on under a pointer that rests on it.
    let shell = r.shell.clone();
    r.vcx
        .update(|window, cx| shell.read(cx).field.clone().focus(window, cx));
    r.vcx.simulate_input("hello");
    r.wait(DEFAULT_DURATION * 10);
    assert_eq!(r.shown(), says(&["a"]));
    r.move_to(point(px(5.), px(5.)));
    r.wait(SECOND / 2);
    assert_eq!(r.shown(), says(&["a"]));
    r.wait(SECOND / 2);
    assert!(r.shown().is_empty(), "it had one second left");
}

/// Edge case: the pointer leaves the window straight from the toast, so it
/// never moves off it.
#[gpui::test]
fn a_pointer_that_left_the_window_holds_nothing(cx: &mut TestAppContext) {
    let mut r = Rig::new(cx);
    r.info("a");
    let at = r.bounds("toast").unwrap().center();
    r.move_to(at);
    r.wait(DEFAULT_DURATION * 10);
    assert_eq!(r.shown(), says(&["a"]));
    r.vcx.simulate_event(MouseExitEvent {
        position: at,
        pressed_button: None,
        modifiers: Modifiers::default(),
    });
    r.draw(true, None);
    r.wait(DEFAULT_DURATION);
    assert!(r.shown().is_empty());
}

#[gpui::test]
fn the_keyboard_in_a_toast_holds_it_and_goes_back(cx: &mut TestAppContext) {
    let mut r = Rig::new(cx);
    let shell = r.shell.clone();
    r.vcx
        .update(|window, cx| shell.read(cx).field.clone().focus(window, cx));
    r.vcx.run_until_parked();
    r.show(Toast::new(ToastKind::Info, message("a")).closable());
    // To the toast itself, then to its close button.
    r.vcx.update(|window, cx| window.focus_next(cx));
    r.wait(DEFAULT_DURATION * 10);
    assert_eq!(r.shown(), says(&["a"]));
    r.vcx.update(|window, cx| window.focus_next(cx));
    r.wait(DEFAULT_DURATION * 10);
    assert_eq!(r.shown(), says(&["a"]));
    assert!(!r.field_focused());
    r.click("toast-close");
    assert!(r.shown().is_empty());
    assert!(r.field_focused());
}

#[gpui::test]
fn its_button_closes_it_runs_and_leaves_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut r = Rig::new(cx);
    let shell = r.shell.clone();
    r.vcx
        .update(|window, cx| shell.read(cx).field.clone().focus(window, cx));
    let runs = Rc::new(Cell::new(0));
    let ran = Rc::clone(&runs);
    r.show(
        Toast::new(ToastKind::Warning, message("a"))
            .detail(message("why"))
            .action(Text::new(Key::Cancel), move |_, _| ran.set(ran.get() + 1)),
    );
    assert!(r.bounds("toast-close").is_none(), "it leaves by itself");
    let at = r.bounds("toast-action").unwrap().center();
    r.click("toast-action");
    // Again while it fades out.
    r.vcx.simulate_click(at, Modifiers::default());
    assert_eq!(runs.get(), 1);
    assert!(r.shown().is_empty());
    assert!(r.field_focused());
}

#[gpui::test]
fn a_toast_can_be_closed_early(cx: &mut TestAppContext) {
    let mut r = Rig::new(cx);
    let id = r.show(Toast::new(ToastKind::Info, message("a")).sticky());
    r.info("b");
    r.vcx.update(|_, cx| toast::dismiss(id, cx));
    assert_eq!(r.shown(), says(&["b"]));
    r.vcx.update(|_, cx| toast::clear(cx));
    assert!(r.shown().is_empty());
}

/// A toast that is not about the server shown outlasts it, until it is
/// closed itself.
#[gpui::test]
fn a_toast_about_the_app_stays_when_the_server_changes(cx: &mut TestAppContext) {
    let mut r = Rig::new(cx);
    r.info("a");
    let id = r.show(Toast::new(ToastKind::Info, message("b")).across_servers());
    r.vcx.update(|_, cx| toast::clear(cx));
    assert_eq!(r.shown(), says(&["b"]));
    r.vcx.update(|_, cx| toast::dismiss(id, cx));
    assert!(r.shown().is_empty());
}

/// Edge case: what the toasts sit next to comes and goes while they show.
#[gpui::test]
fn toasts_sit_in_the_corner_clear_of_the_bar_and_the_popup(cx: &mut TestAppContext) {
    let mut r = Rig::new(cx);
    r.info("a");
    r.info("b");
    // The last one drawn is the newest, the lowest.
    let corner = r.bounds("toast").unwrap();
    assert_eq!(corner.bottom_right(), point(px(984.), px(700. - 50. - 16.)));
    assert_eq!(corner.size.width, px(340.));

    r.draw(true, Some(px(380.)));
    let popup = r.bounds("popup").unwrap();
    let beside = r.bounds("toast").unwrap();
    assert_eq!(beside.right(), popup.left() - px(8.));
    assert_eq!(beside.bottom(), corner.bottom());

    // No room left of it: the corner again, whole and in the window.
    r.draw(true, Some(px(700.)));
    assert_eq!(r.bounds("toast").unwrap(), corner);

    r.draw(false, None);
    let bare = r.bounds("toast").unwrap();
    assert_eq!(bare.bottom_right(), point(px(984.), px(684.)));
}

/// A card in the corner over the bar stays in sight under them.
#[gpui::test]
fn toasts_sit_above_a_card_in_the_corner(cx: &mut TestAppContext) {
    let mut r = Rig::new(cx);
    r.info("a");
    r.shell.clone().update(&mut r.vcx, |s, cx| {
        s.card = true;
        cx.notify();
    });
    r.vcx.run_until_parked();
    let (toast, card) = (r.bounds("toast").unwrap(), r.bounds("card").unwrap());
    assert_eq!(toast.bottom(), card.top() - px(16.));
}
