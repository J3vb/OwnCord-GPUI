//! The edge between a call and the chat beside it: dragged, or moved with
//! the arrow keys while it has the focus. Home and a double click put the
//! default width back, as on the edges of the DM popup.

use gpui::{
    AnyElement, App, Context, FocusHandle, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::CallViewChoices;

use super::super::dm_resize::{EDGE, STEP, STEP_BIG, follow_pointer};
use super::super::shell::ServerShell;
use super::chat_width;

/// The edge of one shell.
pub(super) struct Edge {
    /// Where it was pressed, and the width then, while it is dragged.
    drag: Option<(Pixels, f32)>,
    /// The width while it is dragged.
    live: Option<f32>,
    focus: FocusHandle,
}

impl Edge {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            drag: None,
            live: None,
            focus: cx.focus_handle().tab_stop(true),
        }
    }
}

/// The width after `key`: Left widens the chat, as its left edge moves.
fn after_key(cur: f32, key: &str, big: bool) -> Option<f32> {
    let step = if big { STEP_BIG } else { STEP };
    match key {
        "left" => Some(cur + step),
        "right" => Some(cur - step),
        #[expect(clippy::cast_precision_loss, reason = "a width on the screen")]
        "home" => Some(CallViewChoices::default().chat_width as f32),
        _ => None,
    }
}

impl ServerShell {
    /// The width the user wants for the chat beside the call.
    pub(super) fn wanted_width(&self, cx: &App) -> f32 {
        #[expect(clippy::cast_precision_loss, reason = "a width on the screen")]
        let kept = self.models.read(cx).call_grid.read(cx).choices().chat_width as f32;
        self.call.as_ref().and_then(|c| c.edge.live).unwrap_or(kept)
    }

    fn drag_edge(&mut self, to: Pixels, held: bool, cx: &mut Context<Self>) {
        let Some(slots) = &mut self.call else {
            return;
        };
        let Some((from, start)) = slots.edge.drag else {
            return;
        };
        if !held {
            // The button came up outside the window.
            self.end_edge(cx);
            return;
        }
        let room = f32::from(slots.room.get().width);
        slots.edge.live = chat_width(start - f32::from(to - from), room);
        cx.notify();
    }

    fn end_edge(&mut self, cx: &mut Context<Self>) {
        let Some(slots) = &mut self.call else {
            return;
        };
        if slots.edge.drag.take().is_none() {
            return;
        }
        // A press that never moved changes nothing.
        if let Some(width) = slots.edge.live.take() {
            self.keep_width(width, cx);
        }
        cx.notify();
    }

    /// At once in the view, then in the settings.
    fn keep_width(&mut self, width: f32, cx: &mut Context<Self>) {
        let Some(slots) = &self.call else {
            return;
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a width on the screen: positive and small"
        )]
        let chat_width = width.round() as u32;
        let choices = CallViewChoices {
            chat_width,
            ..self.models.read(cx).call_grid.read(cx).choices()
        };
        let keep = std::rc::Rc::clone(&slots.parts.keep_width);
        let models = self.models.clone();
        models.update(cx, |m, cx| m.set_call_choices(choices, cx));
        keep(chat_width, cx);
        cx.notify();
    }

    /// Likewise the height of the panel of a DM's call; 0 is its own.
    pub(in super::super) fn keep_dm_height(&mut self, dm_height: u32, cx: &mut App) {
        let models = self.models.clone();
        let choices = CallViewChoices {
            dm_height,
            ..models.read(cx).call_grid.read(cx).choices()
        };
        models.update(cx, |m, cx| m.set_call_choices(choices, cx));
        if let Some(slots) = &self.call {
            let keep = std::rc::Rc::clone(&slots.parts.keep_dm_height);
            keep(dm_height, cx);
        }
    }

    fn edge_key(&mut self, ev: &KeyDownEvent, drawn: f32, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return;
        }
        let Some(want) = after_key(drawn, &k.key, k.modifiers.shift) else {
            return;
        };
        cx.stop_propagation();
        let room = self.call.as_ref().map(|c| c.room.get().width);
        if let Some(width) = room.and_then(|r| chat_width(want, f32::from(r))) {
            self.keep_width(width, cx);
        }
    }

    fn press_edge(&mut self, ev: &MouseDownEvent, drawn: f32, cx: &mut Context<Self>) {
        let Some(slots) = &mut self.call else {
            return;
        };
        if ev.click_count == 2 {
            (slots.edge.drag, slots.edge.live) = (None, None);
            if let Some(width) = after_key(drawn, "home", false) {
                self.keep_width(width, cx);
            }
        } else {
            slots.edge.drag = Some((ev.position.x, drawn));
        }
        cx.notify();
    }
}

impl Edge {
    /// The edge, beside a chat drawn `width` wide.
    pub(super) fn render(
        &self,
        width: f32,
        window: &Window,
        cx: &Context<ServerShell>,
    ) -> AnyElement {
        let c = Theme::of(cx).colors;
        let keyed = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let lit = self.drag.is_some() || keyed;
        let edge = div()
            .id("call-chat-edge")
            .debug_selector(|| "call-chat-edge".into())
            .flex_none()
            .w(px(EDGE))
            .h_full()
            .cursor_ew_resize()
            .track_focus(&self.focus)
            .border_l_1()
            .border_color(c.border)
            .hover(move |s| s.bg(c.accent))
            .tooltip(owncord_ui::kit::tooltip(
                Text::new(Key::CallChatResize).resolve(),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.press_edge(ev, width, cx)),
            )
            .on_key_down(
                cx.listener(move |this, ev: &KeyDownEvent, _, cx| this.edge_key(ev, width, cx)),
            );
        if lit { edge.bg(c.accent) } else { edge }.into_any_element()
    }

    /// Follows the pointer wherever it goes, while the edge is dragged.
    pub(super) fn follow(&self, cx: &Context<ServerShell>) -> Option<AnyElement> {
        self.drag?;
        let (moving, ending) = (cx.entity().downgrade(), cx.entity().downgrade());
        Some(follow_pointer(
            move |to, held, _, cx| {
                drop(moving.update(cx, |s, cx| s.drag_edge(to.x, held, cx)));
            },
            move |cx| drop(ending.update(cx, |s, cx| s.end_edge(cx))),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_move_the_edge() {
        assert_eq!(after_key(320., "left", false), Some(336.));
        assert_eq!(after_key(320., "right", true), Some(256.));
        assert_eq!(after_key(500., "home", false), Some(320.));
        assert_eq!(after_key(500., "up", false), None);
    }
}
