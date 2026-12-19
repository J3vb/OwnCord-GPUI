//! A message's pictures (UI-18): one picture or a mosaic, the box reserved
//! from the server's size while it loads, a dashed "Image unavailable" box
//! with Retry image when it fails.

use std::sync::Arc;

use gpui::{
    AnyElement, App, ElementId, IntoElement as _, ObjectFit, ParentElement as _, Styled as _,
    StyledImage as _, Window, div, img, px,
};
use owncord_client::images::ImageState;
use owncord_client::types::{Attachment, SessionId};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};
use owncord_viewmodel::media_layout::{self, MAX_WIDTH, Mosaic, Tile};

use crate::Pictures;

/// The picture blocks of a row, or `None` when it has no pictures.
pub(crate) fn blocks(
    session: SessionId,
    row: usize,
    attachments: &Arc<[Attachment]>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let pictures: Vec<&Attachment> = attachments
        .iter()
        .filter(|a| media_layout::is_picture(a))
        .collect();
    if pictures.is_empty() {
        return None;
    }
    let sizes: Vec<Option<(u32, u32)>> = pictures.iter().map(|a| a.width.zip(a.height)).collect();
    let scale = window.scale_factor();
    let mut out = div()
        .flex()
        .flex_col()
        .gap(px(media_layout::GAP))
        .mt(px(4.));
    let mut next = pictures.iter().zip(&sizes);
    for (b, mosaic) in media_layout::layout(&sizes, MAX_WIDTH)
        .into_iter()
        .enumerate()
    {
        let mut block = div()
            .relative()
            .w(px(mosaic.width))
            .h(px(mosaic.height))
            .rounded(Theme::of(cx).radius.md)
            .overflow_hidden();
        for (t, tile) in mosaic.tiles.iter().enumerate() {
            let Some((a, size)) = next.next() else { break };
            let id = (row, b, t);
            block = block.child(picture(session, a, *size, tile, &mosaic, scale, id, cx));
        }
        out = out.child(block);
    }
    Some(out.into_any_element())
}

/// The box a tile's picture is decoded for, in physical pixels: the tile,
/// or for a cropped tile the picture scaled to cover it.
fn decode_box(size: Option<(u32, u32)>, tile: &Tile, cover: bool, scale: f32) -> (u32, u32) {
    let (mut w, mut h) = (tile.width, tile.height);
    if cover && let Some((pw, ph)) = size.filter(|&(w, h)| w > 0 && h > 0) {
        #[allow(clippy::cast_precision_loss)]
        let (pw, ph) = (pw as f32, ph as f32);
        let s = (w / pw).max(h / ph);
        (w, h) = (pw * s, ph * s);
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let px = |v: f32| (v * scale).ceil().clamp(1.0, 16_384.0) as u32;
    (px(w), px(h))
}

#[allow(clippy::too_many_arguments)]
fn picture(
    session: SessionId,
    a: &Attachment,
    size: Option<(u32, u32)>,
    tile: &Tile,
    mosaic: &Mosaic,
    scale: f32,
    (row, block, ix): (usize, usize, usize),
    cx: &mut App,
) -> AnyElement {
    let colors = Theme::of(cx).colors;
    let (w, h) = decode_box(size, tile, mosaic.cover, scale);
    let place = div()
        .absolute()
        .left(px(tile.x))
        .top(px(tile.y))
        .w(px(tile.width))
        .h(px(tile.height));
    match Pictures::attachment(session, &a.id, w, h, cx) {
        ImageState::Ready(image) => place
            .child(img(image).size_full().object_fit(if mosaic.cover {
                ObjectFit::Cover
            } else {
                ObjectFit::Contain
            }))
            .into_any_element(),
        ImageState::Loading => place
            .bg(colors.bg_tertiary)
            .flex()
            .items_center()
            .justify_center()
            .child(
                icon(IconName::Image)
                    .size(px(24.))
                    .text_color(colors.text_micro),
            )
            .into_any_element(),
        ImageState::Failed(_) => {
            let id = a.id.clone();
            place
                .border_1()
                .border_dashed()
                .border_color(colors.border_strong)
                .flex()
                .flex_col()
                .gap(px(6.))
                .items_center()
                .justify_center()
                .text_color(colors.text_muted)
                .child(icon(IconName::ImageOff).size(px(20.)))
                .child(Text::new(Key::ImageUnavailable).resolve())
                .child(
                    Button::new(
                        ElementId::NamedInteger(
                            format!("retry-image-{block}-{ix}").into(),
                            row as u64,
                        ),
                        ButtonKind::Secondary,
                        Text::new(Key::RetryImage),
                    )
                    .on_click(move |_, cx| Pictures::retry(session, &id, w, h, cx)),
                )
                .into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cropped_tiles_decode_big_enough_to_cover() {
        let tile = Tile {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        };
        assert_eq!(decode_box(Some((1000, 1000)), &tile, true, 1.0), (200, 200));
        assert_eq!(
            decode_box(Some((1000, 1000)), &tile, false, 1.0),
            (200, 100)
        );
        assert_eq!(decode_box(None, &tile, true, 2.0), (400, 200));
        assert_eq!(decode_box(Some((0, 5)), &tile, true, 1.5), (300, 150));
    }
}
