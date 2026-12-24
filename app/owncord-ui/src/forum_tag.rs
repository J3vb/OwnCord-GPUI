//! A forum's tag: in the filter over the posts, in New Post, on a post and
//! in its thread.

use std::sync::Arc;

use gpui::{
    Div, InteractiveElement as _, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ForumBoard, ForumTag, TagId};

use crate::components::label_text;
use crate::row_focus::focus_ring_in;
use crate::theme::ThemeTokens;

/// The height of [`tag_chip`], as that of a small button.
pub const TAG_CHIP_HEIGHT: f32 = 24.;

/// A tag's emoji and name.
pub fn tag_label(tag: &ForumTag) -> SharedString {
    let name = label_text(&tag.name);
    match &tag.emoji {
        Some(emoji) => format!("{} {name}", label_text(emoji)).into(),
        None => name,
    }
}

/// The names of `tags` in the forum's order; one it no longer has is left
/// out.
pub fn tag_labels(board: &ForumBoard, tags: &Arc<[TagId]>) -> Vec<SharedString> {
    let on = board.tags.iter().filter(|tag| tags.contains(&tag.id));
    on.map(tag_label).collect()
}

/// A tag on a post.
pub fn tag_mark(label: SharedString, t: &ThemeTokens) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .rounded(t.radius.sm)
        .bg(t.colors.bg_active)
        // Still a chip on a selected row, which has this ground too.
        .border_1()
        .border_color(t.colors.border)
        .text_size(t.text.xs)
        .text_color(t.colors.text_normal)
        .child(label)
}

/// A tag to press, on or not; `off` when no more can be picked. `name` is
/// its id, for tests too.
pub fn tag_chip(
    t: &ThemeTokens,
    name: String,
    tag: &ForumTag,
    on: bool,
    off: bool,
) -> Stateful<Div> {
    let c = t.colors;
    let ring = focus_ring_in(if on { c.on_accent } else { c.focus_ring });
    gpui_kit::base::revealed(div().id(SharedString::from(name.clone())))
        .debug_selector(move || name)
        .h(px(TAG_CHIP_HEIGHT))
        .px(t.space.s2)
        .flex()
        .items_center()
        .rounded(t.radius.sm)
        .border_1()
        .border_color(if on { c.accent } else { c.border_control })
        .text_size(t.text.sm)
        .focusable()
        .tab_index(0)
        .focus_visible(move |s| s.shadow(ring))
        .map(|d| match (on, off) {
            (true, _) => d.bg(c.accent).text_color(c.on_accent),
            (_, true) => d.opacity(0.5),
            _ => d.hover(move |s| s.bg(c.bg_hover)),
        })
        .when(!off, |d| d.cursor_pointer())
        .child(tag_label(tag))
}
