//! The panel's bottom edge: dragged, or moved with Up and Down while it has
//! the focus. Home and a double click put the panel's own height back. What
//! the user chose stays for the next call and the next start.

use gpui::{
    AnyElement, App, Context, FocusHandle, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement as _, Pixels, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use owncord_ui::kit::tooltip;
use owncord_ui::{Key, Text, Theme};

use super::super::dm_resize::follow_pointer;
use super::CallPanel;

/// The panel's own height.
const DEFAULT_H: f32 = 224.;
/// An arrow key on the edge.
const STEP: f32 = 24.;

/// The edge of one panel.
pub(super) struct Edge {
    drag: Option<Drag>,
    focus: FocusHandle,
}

/// The edge is dragged.
struct Drag {
    /// The pointer's and the panel's height where it began.
    from: Pixels,
    start: f32,
    /// The panel's height once the pointer moved.
    now: Option<f32>,
}

/// The least and the most height that the panel has now.
pub(super) type Limits = (f32, f32);

impl Edge {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            drag: None,
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// The panel is another one now.
    pub(super) fn let_go(&mut self) {
        self.drag = None;
    }
}

impl CallPanel {
    /// The height drawn: the one dragged to, else the one kept, else the
    /// panel's own.
    pub(super) fn height(&self, (least, most): Limits, cx: &App) -> f32 {
        let dragged = self.edge.drag.as_ref().and_then(|d| d.now);
        #[expect(clippy::cast_precision_loss, reason = "a height on the screen")]
        let height = dragged.unwrap_or_else(|| {
            match self.models.read(cx).call_grid.read(cx).choices().dm_height {
                0 => DEFAULT_H,
                kept => kept as f32,
            }
        });
        height.max(least).min(most)
    }

    /// `None` is the panel's own height again.
    fn keep_height(&mut self, height: Option<f32>, cx: &mut Context<Self>) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a height on the screen: positive and small"
        )]
        let height = height.map_or(0, |h| h.round() as u32);
        (self.shell.update(cx, |s, cx| s.keep_dm_height(height, cx))).ok();
        cx.notify();
    }

    fn drag_to(&mut self, y: Pixels, held: bool, (least, most): Limits, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.edge.drag else {
            return;
        };
        if held && drag.now.is_none() && y == drag.from {
            // Some systems report a move with each press.
        } else if held {
            let height = drag.start + f32::from(y - drag.from);
            drag.now = Some(height.max(least).min(most));
            cx.notify();
        } else {
            // The button came up outside the window.
            self.end_drag(cx);
        }
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        // A press that never moved changes nothing.
        if let Some(height) = self.edge.drag.take().and_then(|d| d.now) {
            self.keep_height(Some(height), cx);
        }
        cx.notify();
    }

    fn press_edge(&mut self, ev: &MouseDownEvent, drawn: f32, cx: &mut Context<Self>) {
        if ev.click_count == 2 {
            self.edge.drag = None;
            self.keep_height(None, cx);
        } else {
            self.edge.drag = Some(Drag {
                from: ev.position.y,
                start: drawn,
                now: None,
            });
        }
        cx.notify();
    }

    fn edge_key(
        &mut self,
        ev: &KeyDownEvent,
        drawn: f32,
        (least, most): Limits,
        cx: &mut Context<Self>,
    ) {
        if ev.keystroke.modifiers.modified() {
            return;
        }
        let height = match ev.keystroke.key.as_str() {
            "up" => Some(drawn - STEP),
            "down" => Some(drawn + STEP),
            "home" => None,
            _ => return,
        };
        cx.stop_propagation();
        self.keep_height(height.map(|h| h.max(least).min(most)), cx);
    }

    /// The edge of a panel drawn `drawn` high, and what follows the pointer
    /// while it is dragged.
    pub(super) fn resizer(
        &self,
        drawn: f32,
        limits: Limits,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let c = Theme::of(cx).colors;
        let focused = self.edge.focus.is_focused(window);
        let grip = div()
            .id("call-resize")
            .debug_selector(|| "call-resize".into())
            .track_focus(&self.edge.focus)
            .flex_none()
            .w_full()
            .h(px(12.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_ns_resize()
            .tooltip(tooltip(Text::new(Key::CallResize).resolve()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev, _, cx| this.press_edge(ev, drawn, cx)),
            )
            .on_key_down(cx.listener(move |this, ev, _, cx| this.edge_key(ev, drawn, limits, cx)))
            .child(div().w(px(44.)).h(px(4.)).rounded_full().bg(if focused {
                c.accent
            } else {
                c.border_strong
            }));
        let mut out = vec![grip.into_any_element()];
        if self.edge.drag.is_some() {
            let (moving, ending) = (cx.entity().downgrade(), cx.entity().downgrade());
            out.push(follow_pointer(
                move |to, held, _, cx| {
                    drop(moving.update(cx, |p, cx| p.drag_to(to.y, held, limits, cx)));
                },
                move |cx| drop(ending.update(cx, |p, cx| p.end_drag(cx))),
            ));
        }
        out
    }
}
