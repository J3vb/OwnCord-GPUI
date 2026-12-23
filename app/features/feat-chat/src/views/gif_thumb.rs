//! The small picture of a GIF (UI-124, UI-125): in the picker's grid and in
//! the message box while it waits to go.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement as _, ObjectFit,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window,
    div, img, px,
};
use owncord_client::images::{ImageSource, ImageState};
use owncord_client::types::SessionId;
use owncord_services::gifs::PICKER_ITEM;
use owncord_services::{ExternalContent, Pictures};
use owncord_ui::Theme;
use owncord_ui::kit::{IconName, icon};

use super::gif::{Place, overlay, player};

/// Whether thumbnails may load on the server `key`: the picker is one item
/// to consent to, and its pictures come with it.
pub(super) fn may_load(key: &str, cx: &App) -> bool {
    !ExternalContent::concealed(key, PICKER_ITEM, cx)
}

/// The picture at `preview`, filling its parent of `w` x `h`, which `owner`
/// shows; an icon until it may load, and when it did not.
pub(super) fn thumb(
    session: SessionId,
    key: &str,
    preview: &Arc<str>,
    (w, h): (f32, f32),
    owner: &str,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let colors = Theme::of(cx).colors;
    let place = div().size_full().relative().overflow_hidden();
    let glyph = |name| {
        let glyph = icon(name).size(px(20.)).text_color(colors.text_micro);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(colors.bg_tertiary)
            .child(glyph)
    };
    if ExternalContent::concealed(key, preview, cx) {
        if !may_load(key, cx) {
            return place.child(glyph(IconName::Image)).into_any_element();
        }
        ExternalContent::admit(key, preview, cx);
    }
    // Twice the cell: the picture covers it, whatever its shape.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let side = |v: f32| (v * 2. * window.scale_factor()).ceil().clamp(1., 4096.) as u32;
    let fit = (side(w), side(h));
    let state = Pictures::external(session, preview, fit.0, fit.1, cx);
    let playable = Pictures::animation(session, ImageSource::external(preview), fit, cx);
    let gif = player(playable, owner, Place::Picker, window, cx);
    match state {
        ImageState::Ready(image) => {
            let frame = gif.as_ref().and_then(|g| g.read(cx).frame());
            place
                .id(ElementId::Name(format!("thumb-{owner}").into()))
                .child(
                    img(frame.unwrap_or(image))
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
                .children(gif.iter().flat_map(|g| overlay(g, owner, cx)))
                .when_some(gif.clone(), |d, gif| {
                    d.on_hover(move |on, _, cx| gif.update(cx, |g, cx| g.set_hovered(*on, cx)))
                })
                .into_any_element()
        }
        ImageState::Failed(_) => place.child(glyph(IconName::ImageOff)).into_any_element(),
        ImageState::Loading => place.bg(colors.bg_tertiary).into_any_element(),
    }
}
