//! Fingers where the code listens to a mouse.
//!
//! GPUI makes a finger that moves a scroll, never a drag of the mouse. What
//! can be dragged takes [`finger_drags`] as a child: a finger that starts on
//! it then arrives as the left button of a mouse, so one set of listeners
//! serves both. [`finger_holds`] stands in for the right button, and
//! [`back_is_escape`] for the Escape key.

use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, BackGestureEvent, BackGesturePhase, Bounds, DispatchPhase, Global,
    HitboxBehavior, InputEvent as _, IntoElement, Keystroke, LongPressEvent, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point,
    Styled as _, TouchDragEvent, TouchPhase, Window, canvas, px,
};

/// Two taps this close together are a double click (the values of GPUI's own
/// taps).
const DOUBLE_WITHIN: Duration = Duration::from_millis(400);
const DOUBLE_NEAR: Pixels = px(16.);

/// The finger that drags. A window follows one finger at a time.
#[derive(Default)]
struct Finger {
    /// Where it went down, which every event of its drag repeats.
    down: Option<(AnyWindowHandle, Point<Pixels>)>,
    clicks: usize,
    /// The last touch that did not move: when it lifted, and where.
    tapped: Option<(Instant, Point<Pixels>)>,
    moved: bool,
}

impl Global for Finger {}

/// Covers its parent, which has to be `relative` or `absolute`, and hands it
/// the fingers that go down there as presses, moves and releases of the left
/// mouse button. Such a finger does not scroll and opens no menu.
pub fn finger_drags() -> impl IntoElement {
    canvas(
        |bounds: Bounds<Pixels>, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        |_, hitbox, window, _| {
            window.on_mouse_event(move |ev: &TouchDragEvent, phase, window, cx| {
                if !phase.bubble() {
                    return;
                }
                if ev.phase == TouchPhase::Started {
                    if window.default_prevented() || !hitbox.is_hovered(window) {
                        return;
                    }
                    window.prevent_default();
                }
                follow(ev, window, cx);
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Covers its parent as [`finger_drags`] does, and calls `held` with the place
/// of a finger that stays there: what the right button of a mouse does.
pub fn finger_holds(
    held: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    canvas(
        |bounds: Bounds<Pixels>, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |ev: &LongPressEvent, phase, window, cx| {
                let begins = phase.bubble() && ev.phase == TouchPhase::Started;
                if begins && !window.default_prevented() && hitbox.is_hovered(window) {
                    window.prevent_default();
                    cx.stop_propagation();
                    held(ev.start_position, window, cx);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Makes the swipe from the left edge of a phone's screen press Escape, where
/// nothing under the finger has a use of its own for it: what lies on top
/// closes. The first child of the window's content.
pub fn back_is_escape() -> impl IntoElement {
    let paint = |_, (), window: &mut Window, _: &mut App| window.on_mouse_event(escape_on_back);
    canvas(|_, _, _| {}, paint).absolute().size_0()
}

fn escape_on_back(ev: &BackGestureEvent, phase: DispatchPhase, window: &mut Window, cx: &mut App) {
    if !phase.bubble() || window.default_prevented() {
        return;
    }
    window.prevent_default();
    let Ok(escape) = Keystroke::parse("escape") else {
        return;
    };
    if ev.phase == BackGesturePhase::Committed {
        window.defer(cx, move |window, cx| {
            window.dispatch_keystroke(escape, cx);
        });
    }
}

/// Whether a finger holds what [`finger_drags`] covers: the press that goes
/// through the window is one of a finger, not of a mouse.
pub fn is_down(cx: &App) -> bool {
    cx.try_global::<Finger>().is_some_and(|f| f.down.is_some())
}

fn follow(ev: &TouchDragEvent, window: &mut Window, cx: &mut App) {
    let this = (window.window_handle(), ev.start_position);
    let now = cx.background_executor().now();
    let finger = cx.default_global::<Finger>();
    if ev.phase == TouchPhase::Started {
        let again = finger.tapped.take().is_some_and(|(at, place)| {
            now.duration_since(at) <= DOUBLE_WITHIN
                && (place - ev.position).magnitude() <= f64::from(DOUBLE_NEAR)
        });
        finger.clicks = if again { finger.clicks + 1 } else { 1 };
        finger.down = Some(this);
        finger.moved = false;
    } else if finger.down != Some(this) {
        return;
    }
    let (position, click_count) = (ev.position, finger.clicks);
    let (button, modifiers) = (MouseButton::Left, Modifiers::default());
    let moved = |pressed_button| {
        MouseMoveEvent {
            position,
            pressed_button,
            modifiers,
        }
        .to_platform_input()
    };
    let events: Vec<PlatformInput> = match ev.phase {
        TouchPhase::Started => vec![
            moved(None),
            MouseDownEvent {
                button,
                position,
                modifiers,
                click_count,
                first_mouse: false,
            }
            .to_platform_input(),
        ],
        TouchPhase::Moved => {
            finger.moved |= position != ev.start_position;
            vec![moved(Some(button))]
        }
        TouchPhase::Ended => {
            finger.down = None;
            finger.tapped = (!finger.moved).then_some((now, position));
            vec![
                MouseUpEvent {
                    button,
                    position,
                    modifiers,
                    click_count,
                }
                .to_platform_input(),
            ]
        }
        // As when the button of a mouse comes up outside the window: what
        // follows the pointer lets go, and nothing is clicked.
        TouchPhase::Cancelled => {
            finger.down = None;
            vec![moved(None)]
        }
    };
    cx.stop_propagation();
    // One event is still on its way through the window.
    window.defer(cx, move |window, cx| {
        for event in events {
            window.dispatch_event(event, cx);
        }
    });
}
