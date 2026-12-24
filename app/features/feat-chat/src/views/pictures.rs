//! A message's pictures (UI-18): one picture or a mosaic, the box reserved
//! from the server's size while it loads, a dashed "Image unavailable" box
//! with Retry image when it fails, or its name with Save Image when no retry
//! can help (D-492). A click opens the viewer (UI-22), a right
//! click the picture's menu. A picture marked as a spoiler stays under a
//! cover, not loaded, until the reader clicks it.

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Div, ElementId, Entity, InteractiveElement as _, IntoElement as _, ObjectFit,
    ParentElement as _, RenderImage, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Window, div, img, px, relative,
};
use owncord_client::downloads::shown_file_name;
use owncord_client::images::{DecodeFailure, ImageFailure, ImageSource, ImageState};
use owncord_client::types::{Attachment, SessionId};
use owncord_ui::kit::{IconName, context_menu, icon};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText, over_picture, pressable};
use owncord_viewmodel::media_layout::{self, MAX_WIDTH, Mosaic, Tile};

use super::gif::{GifPlayer, Place, overlay, player};
use super::viewer::{Opener, Target};
use owncord_services::Pictures;

/// What a click on a spoiler's cover does: reveals the picture or video.
pub(crate) type Reveal = Rc<dyn Fn(&mut Window, &mut App)>;

/// What a picture's box does when pressed: a click opens the viewer on
/// `target`, a right click its menu.
pub(super) struct Press {
    pub(super) id: ElementId,
    pub(super) selector: String,
    pub(super) opener: Opener,
    pub(super) target: Target,
    pub(super) scale: f32,
    /// Plays the picture when it is an animation.
    pub(super) gif: Option<Entity<GifPlayer>>,
    /// The file's name, said when only its file can be had.
    pub(super) name: Option<SharedString>,
}

/// The picture blocks of a row, or `None` when it has no pictures. `previews`:
/// the server scales big pictures. `opener` gives what opens the viewer, asked only when the row has pictures;
/// `cover` what reveals the n-th picture while it is a covered spoiler.
#[expect(clippy::too_many_arguments, reason = "one drawing helper")]
pub(crate) fn blocks(
    session: SessionId,
    row: usize,
    attachments: &Arc<[Attachment]>,
    previews: bool,
    opener: &dyn Fn() -> Opener,
    cover: &dyn Fn(usize, &Attachment) -> Option<Reveal>,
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
    let opener = opener();
    let mut out = div()
        .flex()
        .flex_col()
        .gap(px(media_layout::GAP))
        .mt(px(4.));
    let mut next = pictures.iter().zip(&sizes).enumerate();
    for (b, mosaic) in media_layout::layout(&sizes, MAX_WIDTH)
        .into_iter()
        .enumerate()
    {
        // The block shrinks with a narrow column (the DM popup, a narrow
        // window) and keeps its shape; tiles are placed in fractions of it.
        // Its width is set, not the column's (G-454).
        let mut block = div()
            .debug_selector(move || format!("pictures-{row}-{b}"))
            .relative()
            .w(px(mosaic.width))
            .max_w(relative(1.))
            .aspect_ratio(mosaic.width / mosaic.height.max(1.0))
            .rounded(Theme::of(cx).radius.md)
            .overflow_hidden();
        let mut least = (0., 0.);
        for (t, tile) in mosaic.tiles.iter().enumerate() {
            let Some((n, (a, size))) = next.next() else {
                break;
            };
            let id = (row, b, t);
            if let Some(reveal) = cover(n, a) {
                least = COVER_LEAST;
                block = block.child(covered(tile, &mosaic, id, reveal, cx));
                continue;
            }
            let (el, failed) = picture(
                session, a, *size, previews, tile, &mosaic, scale, id, &opener, window, cx,
            );
            if failed {
                least = FAILED_LEAST;
            }
            block = block.child(el);
        }
        // The words of a small or thin picture need more room than it has.
        if mosaic.tiles.len() == 1 && (mosaic.width < least.0 || mosaic.height < least.1) {
            block = block
                .w(px(mosaic.width.max(least.0)))
                .h(px(mosaic.height.max(least.1)));
            block.style().aspect_ratio = None;
        }
        out = out.child(block);
    }
    Some(out.into_any_element())
}

/// The least width and height of a picture's box while it holds the cover of
/// a spoiler, and while it says that the picture failed.
const COVER_LEAST: (f32, f32) = (100., 40.);
const FAILED_LEAST: (f32, f32) = (240., 120.);

/// The box a tile's picture is decoded for, in physical pixels: the tile,
/// or for a cropped tile the picture scaled to cover it.
pub(super) fn decode_box(
    size: Option<(u32, u32)>,
    tile: &Tile,
    cover: bool,
    scale: f32,
) -> (u32, u32) {
    let (mut w, mut h) = (tile.width, tile.height);
    if cover && let Some((pw, ph)) = size.filter(|&(w, h)| w > 0 && h > 0) {
        let (pw, ph) = (pw as f32, ph as f32);
        let s = (w / pw).max(h / ph);
        (w, h) = (pw * s, ph * s);
    }
    let px = |v: f32| (v * scale).ceil().clamp(1.0, 16_384.0) as u32;
    (px(w), px(h))
}

/// The boxes `blocks` decodes pictures of `sizes` for, in order.
pub(super) fn decode_boxes(sizes: &[Option<(u32, u32)>], scale: f32) -> Vec<(u32, u32)> {
    let mut next = sizes.iter();
    let mut out = Vec::with_capacity(sizes.len());
    for mosaic in media_layout::layout(sizes, MAX_WIDTH) {
        for tile in &mosaic.tiles {
            let Some(size) = next.next() else { break };
            out.push(decode_box(*size, tile, mosaic.cover, scale));
        }
    }
    out
}

/// A tile's place in its block as fractions of the block: left, top,
/// width, height.
fn fractions(tile: &Tile, mosaic: &Mosaic) -> [f32; 4] {
    let (w, h) = (mosaic.width.max(1.0), mosaic.height.max(1.0));
    [tile.x / w, tile.y / h, tile.width / w, tile.height / h]
}

/// A tile's place in its block.
fn place(tile: &Tile, mosaic: &Mosaic) -> Div {
    let [left, top, width, height] = fractions(tile, mosaic);
    div()
        .absolute()
        .left(relative(left))
        .top(relative(top))
        .w(relative(width))
        .h(relative(height))
}

/// The cover over a picture marked as a spoiler.
fn covered(
    tile: &Tile,
    mosaic: &Mosaic,
    (row, block, ix): (usize, usize, usize),
    reveal: Reveal,
    cx: &App,
) -> AnyElement {
    let n = block * media_layout::MAX_TILES + ix;
    let id = ElementId::NamedInteger(format!("spoiler-{block}-{ix}").into(), row as u64);
    let cover = place(tile, mosaic)
        .id(id)
        .debug_selector(move || format!("picture-spoiler-{row}-{n}"));
    spoiler_cover(cover, reveal, cx)
}

/// Makes `el` the cover of a spoiler: "Spoiler" in the middle, and a click
/// anywhere on it reveals what it covers.
pub(super) fn spoiler_cover(el: Stateful<Div>, reveal: Reveal, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    pressable(el, cx)
        .bg(c.bg_tertiary)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(c.bg_active))
        .on_click(move |_, window, cx| reveal(window, cx))
        .child(
            over_picture(div(), cx)
                .px(t.space.s3)
                .py(px(4.))
                .rounded_full()
                .text_size(t.text.sm)
                .child(Text::new(Key::PictureSpoiler).resolve()),
        )
        .into_any_element()
}

/// The picture of a tile, and whether it failed.
#[expect(clippy::too_many_arguments, reason = "one drawing helper")]
fn picture(
    session: SessionId,
    a: &Attachment,
    size: Option<(u32, u32)>,
    previews: bool,
    tile: &Tile,
    mosaic: &Mosaic,
    scale: f32,
    (row, block, ix): (usize, usize, usize),
    opener: &Opener,
    window: &mut Window,
    cx: &mut App,
) -> (AnyElement, bool) {
    let size = decode_box(size, tile, mosaic.cover, scale);
    let thumb = media_layout::takes_preview(a, previews, size);
    let id = a.id.clone();
    let state = match Pictures::attachment(session, &a.id, thumb, size, cx) {
        // The server has no preview of a type that only it can show.
        ImageState::Failed(ImageFailure::Unavailable) if media_layout::is_converted(a) => {
            ImageState::Failed(ImageFailure::Decode(DecodeFailure::Unsupported))
        }
        state => state,
    };
    let failed = matches!(state, ImageState::Failed(_));
    let playable = Pictures::animation(session, ImageSource::attachment(&a.id, thumb), size, cx);
    let gif = player(playable, &opener.owner(), Place::Message, window, cx);
    let fit = if mosaic.cover {
        ObjectFit::Cover
    } else {
        ObjectFit::Contain
    };
    let el = picture_box(
        place(tile, mosaic),
        state,
        fit,
        ElementId::NamedInteger(format!("retry-image-{block}-{ix}").into(), row as u64),
        move |cx| Pictures::retry(session, &id, thumb, size, cx),
        Press {
            id: ElementId::NamedInteger(format!("open-image-{block}-{ix}").into(), row as u64),
            selector: format!("picture-{row}-{}", block * media_layout::MAX_TILES + ix),
            opener: opener.clone(),
            target: Target::Attachment(Arc::from(a.id.as_str())),
            scale,
            gif,
            name: Some(shown_file_name(&a.filename).into()),
        },
        cx,
    );
    (el, failed)
}

/// What a picture's box shows for `state`: the picture, a box with an image
/// icon while it loads, or a dashed "Image unavailable" box whose Retry
/// image (`retry`) calls `on_retry`, or saves it when a retry cannot help.
/// A picture shown or loading takes `press`.
pub(super) fn picture_box(
    place: Div,
    state: ImageState<Arc<RenderImage>>,
    fit: ObjectFit,
    retry: ElementId,
    on_retry: impl Fn(&mut App) + 'static,
    press: Press,
    cx: &App,
) -> AnyElement {
    let colors = Theme::of(cx).colors;
    let frame = press.gif.as_ref().and_then(|g| g.read(cx).frame());
    let clickable = |place: Div, press: Press| {
        let Press {
            id,
            selector,
            opener,
            target,
            scale,
            gif,
            ..
        } = press;
        let place = match &gif {
            Some(gif) => place.children(overlay(gif, &selector, cx)),
            None => place,
        };
        let (on_click, on_menu) = (opener.clone(), target.clone());
        // A press leaves the focus where it was, and the viewer gives it back
        // there.
        let el = pressable(place.id(id), cx)
            .debug_selector(move || selector)
            .cursor_pointer()
            .on_click(move |_, window, cx| on_click.open(&target, window, cx))
            .when_some(gif, |d, gif| {
                d.on_hover(move |on, _, cx| gif.update(cx, |g, cx| g.set_hovered(*on, cx)))
            });
        context_menu(el, move |cx| opener.menu(&on_menu, scale, cx)).into_any_element()
    };
    match state {
        ImageState::Ready(image) => {
            let image = frame.unwrap_or(image);
            clickable(place.child(img(image).size_full().object_fit(fit)), press)
        }
        ImageState::Loading => clickable(
            place
                .bg(colors.bg_tertiary)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    icon(IconName::Image)
                        .size(px(24.))
                        .text_color(colors.text_micro),
                ),
            press,
        ),
        ImageState::Failed(f) => match never_shows(f) {
            Some(why) => save_box(place, retry, why, press, cx),
            None => unavailable(place, retry, on_retry, cx),
        },
    }
}

/// Why a picture that failed with `f` never shows here, however often it is
/// tried (IMG-3); `None` when a retry may help.
pub(super) fn never_shows(f: ImageFailure) -> Option<Key> {
    match f {
        ImageFailure::Decode(DecodeFailure::TooLarge) => Some(Key::ImageTooLarge),
        ImageFailure::Decode(_) => Some(Key::ImageNotShown),
        _ => None,
    }
}

/// The box of a picture that never shows: `why`, its file's name, and Save
/// Image instead of a retry.
fn save_box(place: Div, id: ElementId, why: Key, press: Press, cx: &App) -> AnyElement {
    let Press {
        opener,
        target,
        scale,
        name,
        ..
    } = press;
    let button = Button::new(id, ButtonKind::Secondary, Text::new(Key::PictureSave))
        .on_click(move |_, cx| opener.save(&target, scale, cx));
    let button = div().debug_selector(|| "picture-save".into()).child(button);
    failed_box(place, why, name, button, cx)
}

/// The dashed "Image unavailable" box whose Retry image (`retry`) calls
/// `on_retry`.
pub(super) fn unavailable(
    place: Div,
    retry: ElementId,
    on_retry: impl Fn(&mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let button = Button::new(retry, ButtonKind::Secondary, Text::new(Key::RetryImage))
        .on_click(move |_, cx| on_retry(cx));
    let button = div()
        .debug_selector(|| "picture-retry".into())
        .child(button);
    failed_box(place, Key::ImageUnavailable, None, button, cx)
}

fn failed_box(
    place: Div,
    what: Key,
    name: Option<SharedString>,
    button: Div,
    cx: &App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let colors = t.colors;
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
        .child(Text::new(what).resolve())
        .children(name.map(|name| {
            div()
                .max_w_full()
                .px(t.space.s2)
                .truncate()
                .text_size(t.text.xs)
                .child(UserText::new(name).0)
        }))
        .child(button)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_are_placed_in_fractions_of_their_block() {
        let mosaic = &media_layout::layout(&[Some((800, 600)), Some((800, 600))], MAX_WIDTH)[0];
        let [a, b] = [&mosaic.tiles[0], &mosaic.tiles[1]].map(|t| fractions(t, mosaic));
        assert_eq!(a[0], 0.0);
        assert!(
            (b[0] + b[2] - 1.0).abs() < 1e-5,
            "the last tile ends at the right edge"
        );
        assert!((a[3] - 1.0).abs() < 1e-5, "one row fills the height");
        assert!(a[2] < 0.5 && b[0] > 0.5, "the gap stays between them");
    }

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
