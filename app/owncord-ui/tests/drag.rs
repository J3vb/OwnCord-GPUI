//! Following the pointer over the whole window during a drag.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use gpui::{
    Context, IntoElement, Modifiers, MouseButton, Render, Styled as _, TestAppContext, Window,
    canvas, point, px,
};
use owncord_ui::{DragStep, follow_drag};

/// A surface that is being dragged, with the steps it was told.
struct Dragged(Vec<DragStep>);

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        canvas(
            |_, _, _| {},
            move |_, (), window, cx| {
                this.update(cx, |_, cx| {
                    follow_drag(window, cx, |v, step, _, _| v.0.push(step));
                });
            },
        )
        .size_full()
    }
}

/// Another button that goes up is not the end; the left one is, and so is a
/// pointer that comes back without it.
#[gpui::test]
fn only_the_left_button_ends_a_drag(cx: &mut TestAppContext) {
    let (view, vcx) = cx.add_window_view(|_, _| Dragged(Vec::new()));
    vcx.run_until_parked();
    let (here, there) = (point(px(20.), px(20.)), point(px(60.), px(40.)));
    let none = Modifiers::default();
    vcx.simulate_mouse_move(here, MouseButton::Left, none);
    vcx.simulate_mouse_up(here, MouseButton::Middle, none);
    vcx.simulate_mouse_up(here, MouseButton::Right, none);
    vcx.simulate_mouse_move(there, MouseButton::Left, none);
    vcx.simulate_mouse_up(there, MouseButton::Left, none);
    vcx.simulate_mouse_move(here, None, none);
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).0.clone()),
        [
            DragStep::To(here),
            DragStep::To(there),
            DragStep::Released,
            DragStep::Lost
        ]
    );
}
