//! Link previews (UI-20, D-158): the cards the server built for a
//! message's links. A page card has a 4 px accent bar on the left, at most
//! 420 px: the host, the title as a link, the description, and an 80 px
//! thumbnail at the right or, for a wide picture, a large one under the
//! text. A YouTube card shows the title and a 16:9 still with a play
//! button, which plays the video in its place (D-455) where the system can,
//! and else opens the browser. A link to an image on another site
//! is drawn by `external` (UI-21). On a server without cards the same page
//! and video cards are filled from the site itself through the broker
//! (D-211), behind the same Load button.

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement as _, ObjectFit,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledImage as _, WeakEntity,
    Window, div, img, px,
};
use owncord_client::images::{ExternalFailure, ImageFailure, ImageState, PreviewState};
use owncord_client::types::{ImageHash, LinkPreview, LinkPreviewImage, MessageRow, SessionId};
use owncord_ui::RichText;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText};
use owncord_viewmodel::embeds::{
    CardImage, Embed, EmbedKinds, SitePicture, YOUTUBE_STILL, embeds as plan, site_card,
    site_video_title, text_over, youtube_id,
};
use owncord_viewmodel::media_layout::MAX_WIDTH;

use super::external::{self, external_image, load_button};
use super::memo::Memo;
use super::shell::ServerShell;
use super::viewer::Opener;
use owncord_services::ExternalContent;
use owncord_services::pictures::Pictures;
use owncord_services::youtube::{VideoKey, VideoView, YouTube};

/// Side thumbnail, square, in logical pixels.
const SIDE: f32 = 80.;
/// The accent bar's width.
const BAR: f32 = 4.;
/// Horizontal padding inside a card.
const PAD: f32 = 12.;

/// A message's embed plan, with what it was made from.
#[derive(Clone)]
pub(crate) struct Planned {
    rich: Arc<RichText>,
    cards: Arc<[LinkPreview]>,
    server_builds: bool,
    kinds: EmbedKinds,
    embeds: Rc<[Embed]>,
    /// The text over the embeds, when a picture stands in for its end.
    text: Option<Arc<RichText>>,
}

/// Plans by the address of the parsed text they hold, so that the address
/// cannot be another text's while it is kept.
pub(crate) type Plans = Memo<usize, Planned>;

fn planned(plans: &Plans, message: &MessageRow, server_builds: bool, kinds: EmbedKinds) -> Planned {
    let (rich, cards) = (&message.rich, &message.link_cards.cards);
    let good = |p: &Planned| {
        Arc::ptr_eq(&p.cards, cards) && (p.server_builds, p.kinds) == (server_builds, kinds)
    };
    let make = || {
        let embeds = plan(rich, cards, server_builds, kinds);
        Planned {
            rich: Arc::clone(rich),
            cards: Arc::clone(cards),
            server_builds,
            kinds,
            text: text_over(rich, &embeds).map(Arc::new),
            embeds: embeds.into(),
        }
    };
    let key = Arc::as_ptr(rich).addr();
    let kept = plans.get(&key, good, make);
    debug_assert!(Arc::ptr_eq(&kept.rich, rich));
    kept
}

/// The text a row draws: without the link its last picture stands in for.
pub(crate) fn text(
    message: &MessageRow,
    server_builds: bool,
    plans: &Plans,
    cx: &App,
) -> Arc<RichText> {
    let kinds = owncord_services::shown_embeds(cx);
    planned(plans, message, server_builds, kinds)
        .text
        .unwrap_or_else(|| Arc::clone(&message.rich))
}

/// The embeds under a row, or `None` when it has none. `server_builds` is
/// the session's link-card policy; `server` gives its saved server's key,
/// which items from other sites need (consent is per server), and is asked
/// only when such an item is drawn, and `opener` what opens the viewer on
/// an image link.
#[expect(clippy::too_many_arguments, reason = "one drawing helper")]
pub(crate) fn embeds(
    session: SessionId,
    server: impl Fn(&App) -> Option<Arc<str>>,
    row: usize,
    message: &MessageRow,
    server_builds: bool,
    plans: &Plans,
    shell: &WeakEntity<ServerShell>,
    opener: &dyn Fn() -> Opener,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let kinds = owncord_services::shown_embeds(cx);
    let list = planned(plans, message, server_builds, kinds).embeds;
    if list.is_empty() {
        return None;
    }
    let scale = window.scale_factor();
    let mut key: Option<Option<Arc<str>>> = None;
    let mut items: Vec<AnyElement> = Vec::new();
    for (ix, e) in list.iter().cloned().enumerate() {
        let at = (row, ix);
        let item = match e {
            Embed::Card {
                open,
                host,
                title,
                description,
                image,
            } => {
                let image = match image {
                    CardImage::None => CardImage::None,
                    CardImage::Side(i) => CardImage::Side(Pic::server(&i)),
                    CardImage::Wide(i) => CardImage::Wide(Pic::server(&i)),
                };
                let text = (title.as_deref(), description.as_deref());
                Some(card(session, at, &open, &host, text, &image, scale, cx))
            }
            Embed::Video {
                open: url,
                title,
                still,
            } => {
                let still = still.as_ref().map(Pic::server);
                let play = VideoPress {
                    video: opener().video(ix, Arc::clone(&url)),
                    server: key.get_or_insert_with(|| server(cx)).clone(),
                    shell: shell.clone(),
                };
                Some(video(session, at, play, title, still.as_ref(), scale, cx))
            }
            Embed::ExternalImage { url, host } => {
                let Some(k) = key.get_or_insert_with(|| server(cx)).clone() else {
                    continue;
                };
                Some(external_image(
                    session, &k, at, &url, &host, shell, opener, window, cx,
                ))
            }
            Embed::SitePage { url, host } => {
                let Some(k) = key.get_or_insert_with(|| server(cx)).clone() else {
                    continue;
                };
                if ExternalContent::concealed(&k, &url, cx) {
                    Some(load_button(&k, at, &url, &host, shell))
                } else {
                    site_page(session, at, &url, &host, scale, cx)
                }
            }
            Embed::SiteVideo {
                url,
                host,
                still,
                oembed,
            } => {
                let Some(k) = key.get_or_insert_with(|| server(cx)).clone() else {
                    continue;
                };
                if ExternalContent::concealed(&k, &url, cx) {
                    Some(load_button(&k, at, &url, &host, shell))
                } else {
                    let title = match Pictures::preview(session, &oembed, cx) {
                        PreviewState::Ready(p) => site_video_title(&p),
                        _ => None,
                    };
                    let still = Pic {
                        source: Source::Url(still),
                        size: Some(YOUTUBE_STILL),
                    };
                    let play = VideoPress {
                        video: opener().video(ix, Arc::clone(&url)),
                        server: Some(k),
                        shell: shell.clone(),
                    };
                    Some(video(session, at, play, title, Some(&still), scale, cx))
                }
            }
        };
        items.extend(item);
    }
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

/// The card of a page previewed through the broker (D-211): its host alone
/// while it loads, the card once its preview arrived, nothing when the page
/// gave nothing to show, and the failed card when the fetch failed. A
/// picture the site refused or that did not decode is left out; one that
/// did not arrive keeps its box with Retry (and loads after a reconnect).
fn site_page(
    session: SessionId,
    at: (usize, usize),
    url: &Arc<str>,
    host: &str,
    scale: f32,
    cx: &mut App,
) -> Option<AnyElement> {
    let preview = match Pictures::preview(session, url, cx) {
        PreviewState::Ready(p) => p,
        PreviewState::Loading => return Some(loading(at, host, cx)),
        PreviewState::Failed(f) => return Some(failed(session, at, url, host, f, cx)),
    };
    let found = site_card(&preview)?;
    let pic = |p: SitePicture| Pic {
        source: Source::Page(Arc::clone(url)),
        size: p.size,
    };
    let mut image = match found.image {
        CardImage::None => CardImage::None,
        CardImage::Side(p) => CardImage::Side(pic(p)),
        CardImage::Wide(p) => CardImage::Wide(pic(p)),
    };
    if let Some((w, h)) = decode_box(&image, scale)
        && matches!(
            Pictures::preview_image(session, url, w, h, cx),
            ImageState::Failed(f) if f != ImageFailure::Unavailable
        )
    {
        image = CardImage::None;
    }
    if found.title.is_none() && found.description.is_none() && image == CardImage::None {
        return None;
    }
    let text = (found.title.as_deref(), found.description.as_deref());
    Some(card(session, at, url, host, text, &image, scale, cx))
}

/// A page preview still loading: the card with its host line only, so the
/// row grows by the rest once, when the preview arrives.
fn loading((row, ix): (usize, usize), host: &str, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    shell(cx)
        .debug_selector(move || format!("link-loading-{row}-{ix}"))
        .px(px(PAD))
        .py(px(10.))
        .child(
            div()
                .text_size(t.text.xs)
                .text_color(t.colors.text_faint)
                .child(UserText::new(host.to_owned()).0),
        )
        .into_any_element()
}

/// A page preview that failed, as the current client shows it: the host as
/// the title link, "Preview unavailable", and "Retry preview" when the site
/// could not be reached (a refusal is final).
fn failed(
    session: SessionId,
    (row, ix): (usize, usize),
    url: &Arc<str>,
    host: &str,
    failure: ExternalFailure,
    cx: &App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let id = |part: &str| ElementId::NamedInteger(format!("link-{part}-{ix}").into(), row as u64);
    let retry = matches!(
        failure,
        ExternalFailure::Unavailable | ExternalFailure::ExpiredHandle
    )
    .then(|| {
        let url = Arc::clone(url);
        div()
            .debug_selector(move || format!("link-retry-{row}-{ix}"))
            .self_start()
            .flex()
            .child(
                Button::new(
                    id("retry"),
                    ButtonKind::Secondary,
                    Text::new(Key::PreviewRetry),
                )
                .small()
                .on_click(move |_, cx| Pictures::retry_preview(session, &url, cx)),
            )
    });
    shell(cx)
        .debug_selector(move || format!("link-failed-{row}-{ix}"))
        .px(px(PAD))
        .py(px(10.))
        .gap(px(4.))
        .child(title_link(
            url,
            UserText::new(host.to_owned()),
            id("title"),
            cx,
        ))
        .child(
            div()
                .text_size(t.text.sm)
                .text_color(t.colors.text_muted)
                .child(Text::new(Key::PreviewFailed).resolve()),
        )
        .children(retry)
        .into_any_element()
}

/// Where a card's picture comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    /// Stored by the user's server.
    Server(ImageHash),
    /// The picture of the preview of the page at this URL (D-211).
    Page(Arc<str>),
    /// An image on another site at this URL.
    Url(Arc<str>),
}

/// A card's picture and its size, when known.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pic {
    source: Source,
    size: Option<(u32, u32)>,
}

impl Pic {
    fn server(i: &LinkPreviewImage) -> Self {
        Self {
            source: Source::Server(i.hash.clone()),
            size: Some((i.width, i.height)),
        }
    }
}

/// The physical-pixel box to decode a picture of `size` at so it covers
/// `w` x `h` logical pixels. A picture of unknown size is decoded to fit a
/// square three times the larger side, which covers the box for any shape
/// up to 3:1.
fn cover_box(size: Option<(u32, u32)>, w: f32, h: f32, scale: f32) -> (u32, u32) {
    let Some((iw, ih)) = size else {
        let side = (w.max(h) * 3. * scale).ceil().clamp(1., 4096.) as u32;
        return (side, side);
    };
    let (iw, ih) = (iw.max(1) as f32, ih.max(1) as f32);
    let factor = (w / iw).max(h / ih) * scale;
    let side = |v: f32| (v * factor).ceil().clamp(1., 4096.) as u32;
    (side(iw), side(ih))
}

/// The width of a wide card picture.
const WIDE_WIDTH: f32 = MAX_WIDTH - BAR - 2. * PAD;

/// The height of a wide card picture of `size`.
fn wide_height(size: Option<(u32, u32)>) -> f32 {
    let (iw, ih) = size.unwrap_or((16, 9));
    WIDE_WIDTH * ih.max(1) as f32 / iw.max(1) as f32
}

/// The box a card's picture is decoded for.
fn decode_box(image: &CardImage<Pic>, scale: f32) -> Option<(u32, u32)> {
    match image {
        CardImage::None => None,
        CardImage::Side(p) => Some(cover_box(p.size, SIDE, SIDE, scale)),
        CardImage::Wide(p) => Some(cover_box(p.size, WIDE_WIDTH, wide_height(p.size), scale)),
    }
}

/// A card picture, filling its parent; a placeholder while it loads, a
/// retry when it failed.
fn thumbnail(
    session: SessionId,
    pic: &Pic,
    (w, h): (u32, u32),
    id: ElementId,
    cx: &mut App,
) -> AnyElement {
    let c = Theme::of(cx).colors;
    let state = match &pic.source {
        Source::Server(hash) => Pictures::link_card(session, hash, w, h, cx),
        Source::Page(url) => Pictures::preview_image(session, url, w, h, cx),
        Source::Url(url) => Pictures::external(session, url, w, h, cx),
    };
    match state {
        ImageState::Ready(pic) => img(pic)
            .size_full()
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        ImageState::Loading => div().size_full().bg(c.bg_tertiary).into_any_element(),
        ImageState::Failed(_) => {
            let source = pic.source.clone();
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
                .on_click(move |_, _, cx| match &source {
                    Source::Server(hash) => Pictures::retry_link_card(session, hash, w, h, cx),
                    Source::Page(url) => Pictures::retry_preview_image(session, url, w, h, cx),
                    Source::Url(url) => Pictures::retry_external(session, url, w, h, cx),
                })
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

#[expect(clippy::too_many_arguments, reason = "one drawing helper")]
fn card(
    session: SessionId,
    (row, ix): (usize, usize),
    open: &Arc<str>,
    host: &str,
    (title, description): (Option<&str>, Option<&str>),
    image: &CardImage<Pic>,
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
    let fit = decode_box(image, scale).unwrap_or((1, 1));
    let side = match image {
        CardImage::Side(p) => Some(
            div()
                .flex_none()
                .size(px(SIDE))
                .rounded(t.radius.sm)
                .overflow_hidden()
                .child(thumbnail(session, p, fit, id("thumb"), cx))
                .into_any_element(),
        ),
        _ => None,
    };
    let wide = match image {
        CardImage::Wide(p) => Some(
            div()
                .w_full()
                .aspect_ratio(WIDE_WIDTH / wide_height(p.size).max(1.))
                .rounded(t.radius.sm)
                .overflow_hidden()
                .child(thumbnail(session, p, fit, id("wide"), cx))
                .into_any_element(),
        ),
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

/// What a press on a video's play button needs.
#[derive(Clone)]
struct VideoPress {
    video: VideoKey,
    /// The key of the saved server, which holds the consent for other sites.
    server: Option<Arc<str>>,
    shell: WeakEntity<ServerShell>,
}

impl VideoPress {
    /// Plays the video in its card, once its server lets content from other
    /// sites load. What cannot play here opens in the browser.
    fn press(&self, window: &mut Window, cx: &mut App) {
        let url = &self.video.url;
        let id = youtube_id(url).filter(|_| YouTube::plays_here(cx));
        let (Some(id), Some(server)) = (id, &self.server) else {
            cx.open_url(url);
            return;
        };
        if ExternalContent::concealed(server, url, cx) {
            let video = self.video.clone();
            let play = Rc::new(move |window: &mut Window, cx: &mut App| {
                YouTube::play(video.clone(), &id, window, cx);
            });
            external::press(&self.shell, server, url, Some(play), window, cx);
        } else {
            YouTube::play(self.video.clone(), &id, window, cx);
        }
    }
}

/// The still with a play button over it, or a spinner while the player opens.
fn video_still(
    (row, ix): (usize, usize),
    picture: AnyElement,
    opening: bool,
    press: VideoPress,
    cx: &App,
) -> AnyElement {
    let c = Theme::of(cx).colors;
    let round = div()
        .size(px(52.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(c.bg_overlay)
        .text_color(c.text_normal);
    let button = if opening {
        round
            .debug_selector(move || format!("video-link-opening-{row}-{ix}"))
            .child(icon(IconName::Loader).size(px(24.)))
            .into_any_element()
    } else {
        let tip = if YouTube::plays_here(cx) {
            Key::YouTubePlayHere
        } else {
            Key::YouTubePlay
        };
        round
            .id(ElementId::NamedInteger(
                format!("video-link-play-{ix}").into(),
                row as u64,
            ))
            .debug_selector(move || format!("video-link-play-{row}-{ix}"))
            .cursor_pointer()
            .hover(|s| s.bg(c.bg_active))
            .tooltip(owncord_ui::kit::tooltip(Text::new(tip).resolve()))
            .on_click(move |_, window, cx| press.press(window, cx))
            .child(icon(IconName::Play).size(px(24.)))
            .into_any_element()
    };
    div()
        .size_full()
        .relative()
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
                .child(button),
        )
        .into_any_element()
}

/// The line under a video: a link to the browser where the video plays in
/// its card, else a note that playing opens the browser.
fn video_foot((row, ix): (usize, usize), url: &Arc<str>, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let line = div()
        .px(px(PAD))
        .py(px(6.))
        .text_size(t.text.xs)
        .text_color(c.text_muted);
    if !YouTube::plays_here(cx) {
        return line
            .child(Text::new(Key::YouTubeNote).resolve())
            .into_any_element();
    }
    let url = Arc::clone(url);
    line.id(ElementId::NamedInteger(
        format!("video-link-browser-{ix}").into(),
        row as u64,
    ))
    .debug_selector(move || format!("video-link-browser-{row}-{ix}"))
    .self_start()
    .flex()
    .items_center()
    .gap(px(6.))
    .cursor_pointer()
    .hover(|s| s.text_color(c.text_normal))
    .on_click(move |_, _, cx| cx.open_url(&url))
    .child(icon(IconName::ExternalLink).size(px(12.)))
    .child(Text::new(Key::YouTubeOpenBrowser).resolve())
    .into_any_element()
}

fn video(
    session: SessionId,
    (row, ix): (usize, usize),
    press: VideoPress,
    title: Option<Arc<str>>,
    still: Option<&Pic>,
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
    let url = Arc::clone(&press.video.url);
    let view = YouTube::view(&press.video, cx);
    let screen = match view {
        VideoView::Player(player) => div()
            .debug_selector(move || format!("video-link-player-{row}-{ix}"))
            .size_full()
            .child(player)
            .into_any_element(),
        VideoView::FullScreen => div().size_full().bg(gpui::black()).into_any_element(),
        view => {
            let picture = match still {
                Some(p) => thumbnail(
                    session,
                    p,
                    cover_box(p.size, w, w * 9. / 16., scale),
                    id("still"),
                    cx,
                ),
                None => div().size_full().bg(c.bg_tertiary).into_any_element(),
            };
            let opening = matches!(view, VideoView::Opening);
            video_still((row, ix), picture, opening, press, cx)
        }
    };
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
                .child(title_link(&url, title, id("title"), cx)),
        )
        .child(
            div()
                .relative()
                .w_full()
                .aspect_ratio(16. / 9.)
                // The smallest player YouTube allows.
                .when(YouTube::plays_here(cx), |d| d.min_h(px(200.)))
                .child(screen),
        )
        .child(video_foot((row, ix), &url, cx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnails_decode_big_enough_to_cover_their_box() {
        let i = Some((640, 320));
        // A wide picture in an 80 px square: the height decides.
        assert_eq!(cover_box(i, 80., 80., 2.), (320, 160));
        assert_eq!(cover_box(i, 400., 200., 1.), (400, 200));
        assert_eq!(
            cover_box(None, 80., 80., 2.),
            (480, 480),
            "unknown size: a square three times the side"
        );
    }
}
