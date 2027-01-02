//! Following a drag over the whole window, also outside what was pressed.

use gpui::{
    Context, DispatchPhase, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, Window,
};

/// What the pointer does after a press of the left button.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DragStep {
    /// It is here, with the button down.
    To(Point<Pixels>),
    /// The button went up in the window.
    Released,
    /// The button went up where the window could not see it.
    Lost,
}

/// Tells `step` where the pointer goes until the next frame. Called while
/// painting, in each frame of the drag.
pub fn follow_drag<V: 'static>(
    window: &mut Window,
    cx: &Context<V>,
    step: impl Fn(&mut V, DragStep, &mut Window, &mut Context<V>) + Clone + 'static,
) {
    let (moved, released) = (cx.weak_entity(), cx.weak_entity());
    let at_end = step.clone();
    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            let next = if ev.pressed_button == Some(MouseButton::Left) {
                DragStep::To(ev.position)
            } else {
                DragStep::Lost
            };
            moved.update(cx, |v, cx| step(v, next, window, cx)).ok();
        }
    });
    window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
            released
                .update(cx, |v, cx| at_end(v, DragStep::Released, window, cx))
                .ok();
        }
    });
}
