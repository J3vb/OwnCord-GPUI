//! The download button at the top right of a video.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Div, ElementId, InteractiveElement as _, MouseButton, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::types::{Attachment, SessionId};
use owncord_services::downloads::{Download, Downloads};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme, over_picture_button};

use crate::views::files::download_button;

/// When the button is seen, besides with the focus on it.
pub(super) enum Shown {
    /// With the pointer over this group.
    Under(SharedString),
    When(bool),
}

/// Saves the video. While that runs the button is always seen, and stops it.
pub(super) fn save_button(
    session: SessionId,
    a: &Attachment,
    id: impl Into<ElementId>,
    shown: Shown,
    cx: &App,
) -> Div {
    // A press on it is none on the video.
    let corner = (div().absolute().top(px(8.)).right(px(8.)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    let state = Downloads::state(session, &a.id, cx);
    let on_save = a.clone();
    if matches!(state, Some(Download::Running { .. })) {
        let save = move |cx: &mut App| Downloads::save(session, &on_save, cx);
        let button = download_button((id, Key::Download), (session, &a.id), state.as_ref(), save);
        return corner.child(button);
    }
    let ring = owncord_ui::focus_ring(cx);
    let file = a.id.clone();
    let button = over_picture_button(div().id(id), cx)
        .debug_selector(move || format!("download-save-{file}"))
        .size(px(28.))
        .rounded(Theme::of(cx).radius.sm)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .map(|d| match shown {
            Shown::Under(group) => d.opacity(0.).group_hover(group, |s| s.opacity(1.)),
            Shown::When(on) => d.opacity(if on { 1. } else { 0. }),
        })
        .focus_visible(move |s| s.opacity(1.).shadow(ring))
        .tooltip(owncord_ui::kit::tooltip(Text::new(Key::Download).resolve()))
        .on_click(move |_, _, cx| Downloads::save(session, &on_save, cx))
        .child(icon(IconName::Download).size(px(16.)));
    corner.child(button)
}
