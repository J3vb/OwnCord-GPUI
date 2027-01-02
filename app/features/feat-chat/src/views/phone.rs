//! The chat on a phone (UI-270): the screen of J3vb/OwnCord's Android app.
//! The lists come in over the full height, the user bar fills the bottom and
//! the call has a row of its own above it.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::theme::Theme;
use owncord_ui::{Key, Text, toast};

use super::shell::{Fold, ServerShell};

pub(super) mod direct_rows;
mod drawer;
pub(super) mod header;

/// What stands at the bottom of the window.
pub(super) fn bottom(
    shell: &ServerShell,
    fold: Fold,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    if !ServerShell::on_phone(window, cx) {
        return super::chrome::bottom_bar(shell, fold, window, cx).into_any_element();
    }
    let direct_open = (shell.models.read(cx).navigator.read(cx)).direct_open();
    let writing = window.insets().ime.bottom > px(0.);
    if writing && !shell.status_menu && !direct_open {
        // The keyboard takes half the screen: the message box gets the rest.
        return div()
            .relative()
            .flex_none()
            .h_0()
            .flex()
            .justify_end()
            .child(shell.dock().clone())
            .into_any_element();
    }
    div()
        .relative()
        .flex_none()
        .flex()
        .flex_col()
        .child(toast::above_here())
        .child(shell.voice_strip.clone())
        .child(super::chrome::bottom_bar(shell, fold, window, cx))
        .into_any_element()
}

/// The button over the channels that looks for a conversation.
pub(super) fn find_button(cx: &mut Context<ServerShell>) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    owncord_ui::pressable(div().id("sidebar-search"), cx)
        .debug_selector(|| "sidebar-search".into())
        .flex_none()
        .mx(t.space.s3)
        .my(t.space.s2)
        .h(owncord_ui::theme::FINGER)
        .px(t.space.s3)
        .flex()
        .items_center()
        .gap(t.space.s2)
        .rounded(t.radius.md)
        .bg(c.bg_input)
        .border_1()
        .border_color(c.border_control)
        .text_size(t.text.md)
        .text_color(c.text_muted)
        .on_click(cx.listener(|this, _, window, cx| {
            this.close_lists();
            this.toggle_switcher(window, cx);
        }))
        .child(icon(IconName::Search).size(px(16.)).flex_none())
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(Text::new(Key::SidebarSearch).resolve()),
        )
        .into_any_element()
}
