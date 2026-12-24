//! What stands for the cards while a read runs or after it failed.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, div,
};
use owncord_ui::kit::spinner;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};

use super::Slot;
use crate::views::shell::ServerShell;

/// The button that reads the list again.
pub(super) fn retry_button(slot: Slot, cx: &mut Context<ServerShell>) -> AnyElement {
    let t = *Theme::of(cx);
    let me = cx.entity().downgrade();
    let retry = Button::new(
        "pins-retry",
        ButtonKind::Secondary,
        Text::new(Key::ThreadsRetry),
    )
    .small()
    .on_click(move |_, cx| {
        drop(me.update(cx, |s, cx| s.retry_pins(slot, cx)));
    });
    div()
        .debug_selector(|| "pins-retry".into())
        .flex()
        .justify_center()
        .pb(t.space.s2)
        .child(retry)
        .into_any_element()
}

pub(super) fn loading(cx: &mut Context<ServerShell>) -> AnyElement {
    let t = *Theme::of(cx);
    div()
        .debug_selector(|| "pins-loading".into())
        .flex()
        .justify_center()
        .p(t.space.s4)
        .child(spinner())
        .into_any_element()
}
