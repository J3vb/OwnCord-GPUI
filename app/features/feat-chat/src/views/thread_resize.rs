//! The thread panel's width: the handle on its left edge, as the current
//! client's (a port of J3vb/OwnCord `Client/src/pages/main-page/
//! ThreadPanelHost.ts` and its pane resize; AGPL-3.0). Dragging it, or the
//! arrow keys while it has the focus, resizes the panel; Home is the
//! narrowest, End the widest, a double click the default. The width is kept
//! for the next start (D-385).

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use owncord_ui::{Key, Text, Theme};

use super::dm_resize::{EDGE, STEP, follow_pointer};
use super::shell::{Fold, ServerShell};
use super::thread_panel::ThreadPanel;

/// The narrowest, the widest and the default width.
const MIN: f32 = 320.;
const MAX: f32 = 960.;
const DEFAULT: f32 = 380.;
/// What a docked panel leaves of the window: the sidebar and the chat.
const RESERVE: f32 = 640.;
/// The gap beside the member list, while that has a column too.
const MEMBERS_GAP: f32 = 8.;
/// What a panel over the chat leaves of the window.
const OVER_RESERVE: f32 = 48.;

/// The widest the panel can be in a window `window` px wide that keeps
/// `reserve` for the rest, never under [`MIN`].
fn room(window: f32, reserve: f32) -> f32 {
    (window - reserve).clamp(MIN, MAX)
}

/// The width after `key`: Left widens, as the panel's left edge moves.
fn after_key(cur: f32, key: &str, room: f32) -> Option<f32> {
    let next = match key {
        "left" => cur + STEP,
        "right" => cur - STEP,
        "home" => MIN,
        "end" => room,
        _ => return None,
    };
    Some(next.clamp(MIN, room))
}

/// A drag in progress: where it began, the width then, and the width now
/// once the pointer moved.
#[derive(Debug, Clone, Copy)]
pub(super) struct Drag {
    from: Pixels,
    start: f32,
    now: Option<f32>,
}

impl ThreadPanel {
    fn widest(&self, window: &Window, cx: &App) -> f32 {
        let fold = ServerShell::fold(window, cx);
        let members = self.models.read(cx).navigator.read(cx).members_open();
        let reserve = if fold == Fold::Narrow {
            OVER_RESERVE
        } else if ServerShell::members_docked(fold, members) {
            RESERVE + MEMBERS_GAP + super::member_column::kept_width(&self.models, cx)
        } else {
            RESERVE
        };
        room(f32::from(window.viewport_size().width), reserve)
    }

    /// The width drawn: the one dragged to, else the one kept, else the
    /// default, held to what the window allows.
    pub(super) fn width(&self, window: &Window, cx: &App) -> f32 {
        let kept = || self.models.read(cx).layout.read(cx).thread_width();
        (self.drag.and_then(|d| d.now))
            .or_else(|| kept().map(|w| w as f32))
            .unwrap_or(DEFAULT)
            .clamp(MIN, self.widest(window, cx))
    }

    fn keep_width(&mut self, width: Option<f32>, cx: &mut Context<Self>) {
        let width = width.map(|w| w.round() as u32);
        let layout = self.models.read(cx).layout.clone();
        layout.update(cx, |l, _| l.set_thread_width(width));
        cx.notify();
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        // A press that never moved changes nothing.
        if let Some(width) = self.drag.take().and_then(|d| d.now) {
            self.keep_width(Some(width), cx);
        }
        cx.notify();
    }

    fn drag_to(&mut self, x: Pixels, held: bool, window: &Window, cx: &mut Context<Self>) {
        let widest = self.widest(window, cx);
        let Some(d) = self.drag.as_mut() else {
            return;
        };
        if !held {
            // The button came up where we saw nothing (outside the window).
            self.end_drag(cx);
            return;
        }
        d.now = Some((d.start + f32::from(d.from - x)).clamp(MIN, widest));
        cx.notify();
    }

    fn resize_key(&mut self, ev: &KeyDownEvent, window: &Window, cx: &mut Context<Self>) {
        if ev.keystroke.modifiers.modified() {
            return;
        }
        let cur = self.width(window, cx);
        if let Some(next) = after_key(cur, &ev.keystroke.key, self.widest(window, cx)) {
            cx.stop_propagation();
            self.keep_width(Some(next), cx);
        }
    }

    /// The handle, and while it is dragged the listeners that follow the
    /// pointer wherever it goes.
    pub(super) fn resize_handle(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::of(cx);
        // Short of the rounded corners.
        let (accent, corner) = (t.colors.accent, t.radius.panel);
        let handle = div()
            .id("thread-resize")
            .debug_selector(|| "thread-resize".into())
            .absolute()
            .left_0()
            .top(corner)
            .bottom(corner)
            .w(px(EDGE))
            .child(owncord_ui::finger::finger_drags())
            .cursor_ew_resize()
            .track_focus(&self.resize_focus)
            .hover(move |s| s.bg(accent))
            .tooltip(owncord_ui::kit::tooltip(
                Text::new(Key::ThreadResize).resolve(),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    if ev.click_count == 2 {
                        this.drag = None;
                        this.keep_width(None, cx);
                    } else {
                        this.drag = Some(Drag {
                            from: ev.position.x,
                            start: this.width(window, cx),
                            now: None,
                        });
                        cx.notify();
                    }
                }),
            )
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.resize_key(ev, window, cx);
            }));
        let lit = self.drag.is_some() || self.resize_focus.is_focused(window);
        let handle = if lit { handle.bg(accent) } else { handle };
        let follow = self.drag.is_some().then(|| {
            let (moving, ending) = (cx.entity().downgrade(), cx.entity().downgrade());
            follow_pointer(
                move |to, held, window, cx| {
                    drop(moving.update(cx, |p, cx| p.drag_to(to.x, held, window, cx)));
                },
                move |cx| drop(ending.update(cx, |p, cx| p.end_drag(cx))),
            )
        });
        div()
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(EDGE))
            .child(handle)
            .children(follow)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Edge case: a window with little room draws the panel narrower than
    /// what was chosen, never under the least.
    #[test]
    fn the_window_bounds_the_width() {
        assert_eq!(room(1280., RESERVE), 640.);
        assert_eq!(room(1280., RESERVE + MEMBERS_GAP + 240.), 392.);
        assert_eq!(room(3000., RESERVE), MAX);
        assert_eq!(room(900., RESERVE), MIN);
        assert_eq!(room(890., OVER_RESERVE), 842.);
        assert_eq!(room(200., OVER_RESERVE), MIN);
    }

    #[test]
    fn keys_step_and_stop_at_the_ends() {
        assert_eq!(after_key(380., "left", 640.), Some(396.));
        assert_eq!(after_key(380., "right", 640.), Some(364.));
        assert_eq!(after_key(325., "right", 640.), Some(MIN));
        assert_eq!(after_key(635., "left", 640.), Some(640.));
        assert_eq!(after_key(500., "home", 640.), Some(MIN));
        assert_eq!(after_key(500., "end", 640.), Some(640.));
        assert_eq!(after_key(500., "up", 640.), None);
    }
}
