//! What a finger does to an element that a mouse drags, and the swipe back.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use gpui::{
    AppContext as _, BackGestureEvent, BackGesturePhase, Context, Entity, FocusHandle,
    InputEvent as _, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels,
    Point, Render, StatefulInteractiveElement as _, Styled as _, TestAppContext, TouchEvent,
    TouchId, TouchPhase, VisualTestContext, Window, div, point, px, size,
};
use owncord_ui::finger::{back_is_escape, finger_drags, is_down};

/// A handle of 100 x 100 at the top of a list that scrolls.
struct Page {
    focus: FocusHandle,
    said: Vec<String>,
    /// What the list does with the swipe back itself.
    takes_back: bool,
}

impl Page {
    fn say(&mut self, what: impl Into<String>) {
        self.said.push(what.into());
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let handle = div()
            .relative()
            .size(px(100.))
            .flex_none()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                    this.say(format!("down {} {}", ev.click_count, is_down(cx)));
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, _| {
                if ev.pressed_button.is_some() {
                    this.say(format!("to {}", f32::from(ev.position.y)));
                } else {
                    this.say("free");
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.say("up")),
            )
            .child(finger_drags());
        let mut list = div()
            .id("list")
            .size_full()
            .overflow_y_scroll()
            .on_scroll(cx.listener(|this, _, _, _| this.say("scroll")))
            .child(handle)
            .child(div().h(px(900.)));
        if self.takes_back {
            list = list.on_back_gesture(cx.listener(|this, _, _, _| this.say("back")));
        }
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, _| {
                this.say(ev.keystroke.key.clone());
            }))
            .child(back_is_escape())
            .child(list)
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<Page>, VisualTestContext) {
    owncord_ui::testing::init(cx);
    let (page, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(200.), px(300.)), |window, cx| {
            cx.new(|cx| {
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                Page {
                    focus,
                    said: Vec::new(),
                    takes_back: false,
                }
            })
        });
    vcx.run_until_parked();
    (page, vcx)
}

fn touch(vcx: &mut VisualTestContext, phase: TouchPhase, position: Point<Pixels>) {
    let event = TouchEvent {
        id: TouchId(1),
        phase,
        position,
        predicted_position: None,
        force: None,
    };
    vcx.update(|w, cx| w.dispatch_event(event.to_platform_input(), cx));
    vcx.run_until_parked();
}

fn said(page: &Entity<Page>, vcx: &mut VisualTestContext) -> Vec<String> {
    vcx.update(|_, cx| page.update(cx, |p, _| std::mem::take(&mut p.said)))
}

#[gpui::test]
fn a_finger_presses_drags_and_lets_go(cx: &mut TestAppContext) {
    let (page, mut vcx) = open(cx);
    let at = |y: f32| point(px(50.), px(y));
    touch(&mut vcx, TouchPhase::Started, at(50.));
    touch(&mut vcx, TouchPhase::Moved, at(70.));
    // It goes on outside what it holds, and does not scroll the list.
    touch(&mut vcx, TouchPhase::Moved, at(90.));
    touch(&mut vcx, TouchPhase::Ended, at(90.));
    let all = said(&page, &mut vcx);
    assert_eq!(all, ["free", "down 1 true", "to 70", "to 90", "up"]);
    assert!(!vcx.update(|_, cx| is_down(cx)));

    touch(&mut vcx, TouchPhase::Started, at(200.));
    touch(&mut vcx, TouchPhase::Moved, at(150.));
    touch(&mut vcx, TouchPhase::Ended, at(150.));
    assert!(said(&page, &mut vcx).iter().all(|s| s == "scroll"));
}

#[gpui::test]
fn two_taps_are_a_double_click(cx: &mut TestAppContext) {
    let (page, mut vcx) = open(cx);
    let at = point(px(50.), px(50.));
    for _ in 0..2 {
        touch(&mut vcx, TouchPhase::Started, at);
        touch(&mut vcx, TouchPhase::Ended, at);
    }
    let all = said(&page, &mut vcx);
    let once = ["free", "down 1 true", "up"];
    assert_eq!(all[..3], once);
    assert_eq!(all[3..], ["free", "down 2 true", "up"]);
}

/// Edge case: the system takes the finger away in the middle of a drag.
#[gpui::test]
fn a_drag_that_is_taken_away_lets_go(cx: &mut TestAppContext) {
    let (page, mut vcx) = open(cx);
    touch(&mut vcx, TouchPhase::Started, point(px(50.), px(50.)));
    touch(&mut vcx, TouchPhase::Moved, point(px(50.), px(70.)));
    touch(&mut vcx, TouchPhase::Cancelled, point(px(50.), px(70.)));
    assert_eq!(said(&page, &mut vcx).last().unwrap(), "free");
    assert!(!vcx.update(|_, cx| is_down(cx)));
}

#[gpui::test]
fn the_swipe_back_is_escape_where_nothing_takes_it(cx: &mut TestAppContext) {
    let (page, mut vcx) = open(cx);
    let swipe = |vcx: &mut VisualTestContext, end| {
        for phase in [BackGesturePhase::Started, end] {
            vcx.simulate_event(BackGestureEvent {
                phase,
                start_position: point(px(2.), px(150.)),
                progress: 0.,
            });
        }
        vcx.run_until_parked();
    };
    swipe(&mut vcx, BackGesturePhase::Cancelled);
    assert!(said(&page, &mut vcx).is_empty());
    swipe(&mut vcx, BackGesturePhase::Committed);
    assert_eq!(said(&page, &mut vcx), ["escape"]);

    vcx.update(|window, cx| {
        page.update(cx, |p, _| p.takes_back = true);
        window.refresh();
    });
    vcx.run_until_parked();
    swipe(&mut vcx, BackGesturePhase::Committed);
    assert_eq!(said(&page, &mut vcx), ["back", "back"]);
}
