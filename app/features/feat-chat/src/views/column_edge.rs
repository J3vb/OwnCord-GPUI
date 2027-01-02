//! The left edge of a column on the right side of the shell. Dragging it, or
//! the arrow keys while it has the focus, resizes the column. Home and a
//! double click put the default width back, as on the edges of the DM popup.

use gpui::{
    App, Context, FocusHandle, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement as _, Pixels, Stateful,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use owncord_ui::{Key, Text, Theme};

use super::dm_resize::{EDGE, STEP, STEP_BIG, follow_pointer};
use super::shell::ServerShell;

/// An edge of the shell, and what the user does to it now.
pub(super) struct ColumnEdge {
    focus: FocusHandle,
    /// Where it was pressed, and the width then.
    drag: Option<(Pixels, f32)>,
    /// The width once the pointer moved.
    live: Option<f32>,
}

impl ColumnEdge {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            drag: None,
            live: None,
        }
    }

    /// The width while the edge is dragged.
    pub(super) fn live(&self) -> Option<f32> {
        self.live
    }
}

/// Which edge, and whose width it is.
#[derive(Clone, Copy)]
pub(super) struct Side {
    pub(super) id: &'static str,
    pub(super) label: Key,
    pub(super) edge: fn(&mut ServerShell) -> Option<&mut ColumnEdge>,
    /// Keeps the width; `None` is the default again.
    pub(super) keep: fn(&mut ServerShell, Option<u32>, &mut Context<ServerShell>),
}

/// What a key does to the width.
#[derive(Debug, PartialEq)]
enum Next {
    Width(f32),
    Default,
}

/// Left widens, as the column's left edge moves.
fn after_key(width: f32, key: &str, big: bool, (least, most): (f32, f32)) -> Option<Next> {
    let step = if big { STEP_BIG } else { STEP };
    let next = match key {
        "left" => width + step,
        "right" => width - step,
        "home" => return Some(Next::Default),
        _ => return None,
    };
    Some(Next::Width(next.clamp(least, most)))
}

impl Side {
    fn keep_width(self, shell: &mut ServerShell, width: f32, cx: &mut Context<ServerShell>) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a width on the screen: positive and small"
        )]
        (self.keep)(shell, Some(width.round() as u32), cx);
        cx.notify();
    }

    fn drag_to(
        self,
        shell: &mut ServerShell,
        x: Pixels,
        (least, most): (f32, f32),
        cx: &mut Context<ServerShell>,
    ) {
        let Some(edge) = (self.edge)(shell) else {
            return;
        };
        if let Some((from, start)) = edge.drag {
            edge.live = Some((start + f32::from(from - x)).clamp(least, most));
            cx.notify();
        }
    }

    fn end(self, shell: &mut ServerShell, cx: &mut Context<ServerShell>) {
        let Some(edge) = (self.edge)(shell) else {
            return;
        };
        edge.drag = None;
        // A press that never moved changes nothing.
        if let Some(width) = edge.live.take() {
            self.keep_width(shell, width, cx);
        }
        cx.notify();
    }

    /// The edge of a column `width` wide, which can be from the least to the
    /// most of `range`; the caller places it. While it is dragged it follows
    /// the pointer wherever that goes.
    pub(super) fn handle(
        self,
        edge: &ColumnEdge,
        width: f32,
        range: (f32, f32),
        cx: &mut Context<ServerShell>,
    ) -> Stateful<gpui::Div> {
        let accent = Theme::of(cx).colors.accent;
        let dragging = edge.drag.is_some();
        let follow = dragging.then(|| {
            let (moving, ending) = (cx.entity().downgrade(), cx.entity().downgrade());
            follow_pointer(
                move |to, held, _, cx| {
                    drop(moving.update(cx, |shell, cx| {
                        if held {
                            self.drag_to(shell, to.x, range, cx);
                        } else {
                            // The button came up outside the window.
                            self.end(shell, cx);
                        }
                    }));
                },
                move |cx| drop(ending.update(cx, |shell, cx| self.end(shell, cx))),
            )
        });
        div()
            .id(self.id)
            .debug_selector(move || self.id.into())
            .relative()
            .w(px(EDGE))
            .child(owncord_ui::finger::finger_drags())
            .cursor_ew_resize()
            .track_focus(&edge.focus)
            .hover(move |s| s.bg(accent))
            .focus_visible(move |s| s.bg(accent))
            .when(dragging, |d| d.bg(accent))
            .tooltip(owncord_ui::kit::tooltip(Text::new(self.label).resolve()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |shell, ev: &MouseDownEvent, window, cx| {
                    // The focus stays where the user writes.
                    window.prevent_default();
                    let twice = ev.click_count == 2;
                    if let Some(edge) = (self.edge)(shell) {
                        edge.live = None;
                        edge.drag = (!twice).then_some((ev.position.x, width));
                    }
                    if twice {
                        (self.keep)(shell, None, cx);
                    }
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |shell, ev: &KeyDownEvent, _, cx| {
                let (key, held) = (&ev.keystroke.key, ev.keystroke.modifiers);
                if held.control || held.alt || held.platform {
                    return;
                }
                let Some(next) = after_key(width, key, held.shift, range) else {
                    return;
                };
                cx.stop_propagation();
                match next {
                    Next::Width(width) => self.keep_width(shell, width, cx),
                    Next::Default => {
                        (self.keep)(shell, None, cx);
                        cx.notify();
                    }
                }
            }))
            .children(follow.map(|f| f.into_any_element()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_step_and_stop_at_the_ends() {
        let range = (200., 360.);
        let key = |width, key, big| after_key(width, key, big, range);
        assert_eq!(key(240., "left", false), Some(Next::Width(256.)));
        assert_eq!(key(240., "right", false), Some(Next::Width(224.)));
        assert_eq!(key(240., "left", true), Some(Next::Width(304.)));
        assert_eq!(key(205., "right", false), Some(Next::Width(200.)));
        assert_eq!(key(320., "left", true), Some(Next::Width(360.)));
        assert_eq!(key(300., "home", false), Some(Next::Default));
        assert_eq!(key(240., "up", false), None);
    }
}
