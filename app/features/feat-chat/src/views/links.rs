//! Link previews (UI-20, D-158): the cards the server built for a
//! message's links. A page card has a 4 px accent bar on the left, at most
//! 420 px: the host, the title as a link, the description, and an 80 px
//! thumbnail at the right or, for a wide picture, a large one under the
//! text. A YouTube card shows the title and a 16:9 still with a play
//! button; playing opens the browser. A link to an image on another site
//! is drawn by `external` (UI-21).

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement as _, ObjectFit,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledImage as _, WeakEntity,
    Window, div, img, px,
};
use owncord_client::images::ImageState;
use owncord_client::types::{LinkPreviewImage, MessageRow, SessionId};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme, UserText};
use owncord_viewmodel::embeds::{CardImage, Embed, embeds as plan};
use owncord_viewmodel::media_layout::MAX_WIDTH;

use super::external::external_image;
use super::shell::ServerShell;
use crate::pictures::Pictures;

/// Side thumbnail, square, in logical pixels.
const SIDE: f32 = 80.;
/// The accent bar's width.
const BAR: f32 = 4.;
/// Horizontal padding inside a card.
const PAD: f32 = 12.;

/// The embeds under a row, or `None` when it has none. `server_builds` is
/// the session's link-card policy; `server` its saved server's key, which
/// items from other sites need (consent is per server).
#[allow(clippy::too_many_arguments)]
pub(crate) fn embeds(
    session: SessionId,
    server: Option<&Arc<str>>,
    row: usize,
    message: &MessageRow,
    server_builds: bool,
    shell: &WeakEntity<ServerShell>,
    window: &Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let list = plan(&message.rich, &message.link_cards.cards, server_builds);
    if list.is_empty() {
        return None;
    }
    let scale = window.scale_factor();
    let items: Vec<AnyElement> = list
        .into_iter()
        .enumerate()
        .filter_map(|(ix, e)| match e {
            Embed::Card {
                open,
                host,
                title,
                description,
                image,
            } => Some(card(
                session,
                (row, ix),
                &open,
                &host,
                title.as_deref(),
                description.as_deref(),
                &image,
                scale,
                cx,
            )),
            Embed::Video { open, title, still } => Some(video(
                session,
                (row, ix),
                &open,
                title,
                still.as_ref(),
                scale,
                cx,
            )),
            Embed::ExternalImage { url, host } => Some(external_image(
                session,
                server?,
                (row, ix),
                &url,
                &host,
                shell,
                scale,
                cx,
            )),
        })
        .collect();
    if items.is_empty() {
        return None;
    }
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .pt(px(4.))
            .children(items)
            .into_any_element(),
    )
}

/// The physical-pixel box to decode `i` at so it covers `w` x `h` logical
/// pixels.
fn cover_box(i: &LinkPreviewImage, w: f32, h: f32, scale: f32) -> (u32, u32) {
    let (iw, ih) = (i.width.max(1) as f32, i.height.max(1) as f32);
    let factor = (w / iw).max(h / ih) * scale;
    let side = |v: f32| (v * factor).ceil().clamp(1., 4096.) as u32;
    (side(iw), side(ih))
}

/// A thumbnail from the server, filling its parent; a placeholder while it
/// loads, a retry when it failed.
fn thumbnail(
    session: SessionId,
    image: &LinkPreviewImage,
    (w, h): (u32, u32),
    id: ElementId,
    cx: &mut App,
) -> AnyElement {
    let c = Theme::of(cx).colors;
    match Pictures::link_card(session, &image.hash, w, h, cx) {
        ImageState::Ready(pic) => img(pic)
            .size_full()
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        ImageState::Loading => div().size_full().bg(c.bg_tertiary).into_any_element(),
        ImageState::Failed(_) => {
            let hash = image.hash.clone();
            div()
                .id(id)
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(c.bg_tertiary)
                .text_color(c.text_muted)
                .cursor_pointer()
                .tooltip(owncord_ui::kit::tooltip(
                    Text::new(Key::RetryImage).resolve(),
                ))
                .on_click(move |_, _, cx| Pictures::retry_link_card(session, &hash, w, h, cx))
                .child(icon(IconName::ImageOff).size(px(20.)))
                .into_any_element()
        }
    }
}

/// The shell every card shares: accent bar, background, width.
fn shell(cx: &App) -> gpui::Div {
    let t = *Theme::of(cx);
    let c = t.colors;
    div()
        .w_full()
        .max_w(px(MAX_WIDTH))
        .flex()
        .flex_col()
        .bg(c.bg_secondary)
        .border_l(px(BAR))
        .border_color(c.accent)
        .rounded(t.radius.md)
        .overflow_hidden()
}

/// The title as a link: opens `open` in the browser.
fn title_link(open: &Arc<str>, text: UserText, id: ElementId, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    let url = Arc::clone(open);
    div()
        .id(id)
        .text_size(t.text.md)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(t.colors.text_link)
        .cursor_pointer()
        .hover(|s| s.underline())
        .on_click(move |_, _, cx| cx.open_url(&url))
        .child(text.0)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn card(
    session: SessionId,
    (row, ix): (usize, usize),
    open: &Arc<str>,
    host: &str,
    title: Option<&str>,
    description: Option<&str>,
    image: &CardImage,
    scale: f32,
    cx: &mut App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let id = |part: &str| ElementId::NamedInteger(format!("link-{part}-{ix}").into(), row as u64);
    let text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .text_size(t.text.xs)
                .text_color(c.text_faint)
                .child(UserText::new(host.to_owned()).0),
        )
        .when_some(title, |d, title| {
            d.child(title_link(
                open,
                UserText::new(title.to_owned()),
                id("title"),
                cx,
            ))
        })
        .when_some(description, |d, desc| {
            d.child(
                div()
                    .text_size(t.text.sm)
                    .text_color(c.text_normal)
                    .line_clamp(4)
                    .child(UserText::new(desc.to_owned()).0),
            )
        });
    let side = match image {
        CardImage::Side(i) => Some(
            div()
                .flex_none()
                .size(px(SIDE))
                .rounded(t.radius.sm)
                .overflow_hidden()
                .child(thumbnail(
                    session,
                    i,
                    cover_box(i, SIDE, SIDE, scale),
                    id("thumb"),
                    cx,
                ))
                .into_any_element(),
        ),
        _ => None,
    };
    let wide = match image {
        CardImage::Wide(i) => {
            let w = MAX_WIDTH - BAR - 2. * PAD;
            let h = w * i.height as f32 / i.width.max(1) as f32;
            Some(
                div()
                    .w_full()
                    .aspect_ratio(i.width.max(1) as f32 / i.height.max(1) as f32)
                    .rounded(t.radius.sm)
                    .overflow_hidden()
                    .child(thumbnail(
                        session,
                        i,
                        cover_box(i, w, h, scale),
                        id("wide"),
                        cx,
                    ))
                    .into_any_element(),
            )
        }
        _ => None,
    };
    shell(cx)
        .debug_selector(move || format!("link-card-{row}-{ix}"))
        .px(px(PAD))
        .py(px(10.))
        .gap(px(10.))
        .child(
            div()
                .flex()
                .gap(px(12.))
                .items_start()
                .child(text)
                .children(side),
        )
        .children(wide)
        .into_any_element()
}

fn video(
    session: SessionId,
    (row, ix): (usize, usize),
    open: &Arc<str>,
    title: Option<Arc<str>>,
    still: Option<&LinkPreviewImage>,
    scale: f32,
    cx: &mut App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let id =
        |part: &str| ElementId::NamedInteger(format!("video-link-{part}-{ix}").into(), row as u64);
    let title = match title {
        Some(s) => UserText::new(s.to_string()),
        None => UserText::new(Text::new(Key::YouTubeFallbackTitle).resolve()),
    };
    let w = MAX_WIDTH - BAR;
    let picture = match still {
        Some(i) => thumbnail(
            session,
            i,
            cover_box(i, w, w * 9. / 16., scale),
            id("still"),
            cx,
        ),
        None => div().size_full().bg(c.bg_tertiary).into_any_element(),
    };
    let url = Arc::clone(open);
    shell(cx)
        .debug_selector(move || format!("video-link-{row}-{ix}"))
        .child(
            div()
                .px(px(PAD))
                .pt(px(10.))
                .pb(px(8.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(t.text.xs)
                        .text_color(c.text_faint)
                        .child("YouTube"),
                )
                .child(title_link(open, title, id("title"), cx)),
        )
        .child(
            div()
                .relative()
                .w_full()
                .aspect_ratio(16. / 9.)
                .child(picture)
                .child(
                    div()
                        .absolute()
                        .size_full()
                        .top_0()
                        .left_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .id(id("play"))
                                .debug_selector(move || format!("video-link-play-{row}-{ix}"))
                                .size(px(52.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(c.bg_overlay)
                                .text_color(c.text_normal)
                                .cursor_pointer()
                                .hover(|s| s.bg(c.bg_active))
                                .tooltip(owncord_ui::kit::tooltip(
                                    Text::new(Key::YouTubePlay).resolve(),
                                ))
                                .on_click(move |_, _, cx| cx.open_url(&url))
                                .child(icon(IconName::Play).size(px(24.))),
                        ),
                ),
        )
        .child(
            div()
                .px(px(PAD))
                .py(px(6.))
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(Text::new(Key::YouTubeNote).resolve()),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::ImageHash;

    #[test]
    fn thumbnails_decode_big_enough_to_cover_their_box() {
        let i = LinkPreviewImage {
            hash: ImageHash::parse(&"b".repeat(64)).expect("hash"),
            width: 640,
            height: 320,
        };
        // A wide picture in an 80 px square: the height decides.
        assert_eq!(cover_box(&i, 80., 80., 2.), (320, 160));
        assert_eq!(cover_box(&i, 400., 200., 1.), (400, 200));
    }
}
