//! The line that stands for the messages of blocked people in a row (UI-85):
//! how many there are, and Show or Hide.
//!
//! Words and place as J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/messaging/message-list/renderers.ts`
//! (`renderBlockedRun`).

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::types::MessageKey;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::message_row::{RowLook, under_dividers};
use owncord_ui::{Key, Text, Theme, word_button};

use super::messages::RowContext;

/// The line of a run of `count` messages that starts at row `ix`.
pub(super) fn blocked_line(
    (ix, head): (usize, MessageKey),
    (count, open): (usize, bool),
    (day, new_line, look): (Option<SharedString>, Option<SharedString>, RowLook),
    ctx: &Rc<RowContext>,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let window = ctx.window.clone();
    let (at, avatars) = (ix.to_string(), look == RowLook::Cosy);
    let line = run_line(&at, (count, open), avatars, cx, move |cx| {
        window.update(cx, |w, cx| {
            if w.toggle_run(head) {
                cx.notify();
            }
        });
    })
    .pl(t.space.s4)
    .pr(t.layout.message_content_right)
    // Not a margin: the list does not count an item's own (G-671).
    .pt(t.layout.message_group_spacing + px(4.))
    .pb(px(4.));
    under_dividers(line, day, new_line.as_deref(), look, cx)
}

/// What the line `at` says and its Show or Hide. With `avatars` its mark
/// stands under those of the messages.
pub(super) fn run_line(
    at: &str,
    (count, open): (usize, bool),
    avatars: bool,
    cx: &App,
    toggle: impl Fn(&mut App) + 'static,
) -> Div {
    let t = Theme::of(cx);
    let muted = t.colors.text_muted;
    let text = match count {
        1 => Text::new(Key::BlockedRunOne),
        n => Text::new(Key::BlockedRunMany).arg("count", n.to_string()),
    };
    let word = if open {
        Key::BlockedRunHide
    } else {
        Key::BlockedRunShow
    };
    let line = format!("blocked-run-{at}");
    let toggle_at = format!("blocked-toggle-{at}");
    let button = ElementId::Name(line.clone().into());
    div()
        .debug_selector(move || line)
        .w_full()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .text_size(t.text.md)
        .text_color(muted)
        .child(
            div()
                .flex_none()
                .flex()
                .justify_center()
                .w(px(if avatars { 40. } else { 16. }))
                .child(icon(IconName::Ban).size(px(16.)).text_color(muted)),
        )
        .child(div().min_w_0().truncate().child(text.resolve()))
        .child(
            word_button(button, word, cx)
                .debug_selector(move || toggle_at)
                .on_click(move |_, _, cx| toggle(cx)),
        )
}
