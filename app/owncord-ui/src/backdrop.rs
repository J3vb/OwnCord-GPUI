//! The picture behind the messages (UI-126): it fills its place, and the
//! chat's own colour lies over it as much as the theme says.

use std::sync::Arc;

use gpui::{
    AnyElement, Hsla, InteractiveElement as _, IntoElement as _, ObjectFit, ParentElement as _,
    Pixels, RenderImage, Styled as _, StyledImage as _, div, img,
};

/// `image` over the whole of the element it is the first child of, covered
/// `dim` percent by `chat`. That element is `relative` and has `radius`
/// round corners.
#[must_use]
pub fn backdrop(image: Arc<RenderImage>, dim: u8, chat: Hsla, radius: Pixels) -> AnyElement {
    div()
        .debug_selector(|| "backdrop".into())
        .absolute()
        .inset_0()
        .overflow_hidden()
        .rounded(radius)
        .child(
            img(image)
                .absolute()
                .inset_0()
                .size_full()
                .rounded(radius)
                .object_fit(ObjectFit::Cover),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .bg(chat.opacity(f32::from(dim.min(100)) / 100.)),
        )
        .into_any_element()
}
