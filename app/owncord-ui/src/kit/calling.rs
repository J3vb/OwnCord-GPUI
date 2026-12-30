//! The picture of somebody whom a call rings at.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, BoxShadow, ElementId, IntoElement,
    ParentElement as _, Styled as _, div, ease_in_out, point, px,
};

use crate::theme::Theme;

/// How long one wave takes, and how far it goes.
const WAVE: Duration = Duration::from_millis(1400);
const REACH: f32 = 12.;
/// How strong the wave begins.
const BEGINS: f32 = 0.6;

/// `face`, a round picture, dimmed with a green wave that goes out from it;
/// no wave where the user wants less motion.
///
/// After J3vb/OwnCord (AGPL-3.0) `Client/src/styles/app/dm-call.css`
/// (`.dcp-avatar--ringing`).
pub fn calling(id: impl Into<ElementId>, face: impl IntoElement, cx: &App) -> AnyElement {
    let green = Theme::of(cx).colors.text_positive;
    let face = div().flex_none().rounded_full().opacity(0.55).child(face);
    if cx.reduce_motion() {
        return face.into_any_element();
    }
    face.with_animation(id, Animation::new(WAVE).repeat(), move |d, at| {
        // Out in the first half, back in the second.
        let out = ease_in_out(1. - (2. * at - 1.).abs());
        d.shadow(vec![BoxShadow {
            color: green.opacity(BEGINS * (1. - out)),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(REACH * out),
            inset: false,
        }])
    })
    .into_any_element()
}
