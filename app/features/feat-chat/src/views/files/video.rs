//! A video's card: a poster in the clip's shape, or the cover over one
//! marked as a spoiler.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px, relative,
};
use owncord_client::downloads::shown_file_name;
use owncord_client::types::{Attachment, SessionId};
use owncord_services::downloads::{Download, Downloads, failure_text};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme, UserText, over_picture, over_picture_button};
use owncord_viewmodel::files::size_text;
use owncord_viewmodel::media_layout;

use super::download_button;
use crate::views::pictures::{Reveal, spoiler_cover};

/// The 16:9 box of a video.
fn poster_box(a: &Attachment, cx: &App) -> Div {
    let t = *Theme::of(cx);
    let (width, height) = media_layout::video_box(a.width.zip(a.height));
    div()
        .relative()
        .w(px(width))
        .max_w_full()
        .aspect_ratio(width / height)
        // Black in every theme, as around a playing picture.
        .bg(gpui::black())
        .rounded(t.radius.md)
        .overflow_hidden()
}

/// The cover over a video marked as a spoiler, its name included.
pub(super) fn covered_poster(
    a: &Attachment,
    (row, ix): (usize, usize),
    reveal: Reveal,
    cx: &App,
) -> AnyElement {
    let id = ElementId::NamedInteger(format!("video-spoiler-{ix}").into(), row as u64);
    let cover = poster_box(a, cx)
        .id(id)
        .debug_selector(move || format!("video-spoiler-{row}-{ix}"));
    spoiler_cover(cover, reveal, cx)
}

/// A video's poster: the play button opens it in the system's player
/// (downloading it into the account's cache first), a button at the top
/// right saves it and shows under the pointer or on focus.
pub(super) fn poster(
    session: SessionId,
    a: &Attachment,
    (row, ix): (usize, usize),
    cx: &mut App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let state = Downloads::state(session, &a.id, cx);
    let saving = Downloads::saving(session, &a.id, cx);
    let id = |part: &str| ElementId::NamedInteger(format!("video-{part}-{ix}").into(), row as u64);
    let center: AnyElement = match &state {
        Some(d @ Download::Running { .. }) => div()
            .text_size(t.text.sm)
            .child(
                Text::new(if saving {
                    Key::Downloading
                } else {
                    Key::VideoOpening
                })
                .arg("percent", d.percent().unwrap_or(0).to_string())
                .resolve(),
            )
            .into_any_element(),
        _ => icon(IconName::Play).size(px(24.)).into_any_element(),
    };
    let label: SharedString =
        format!("{} · {}", shown_file_name(&a.filename), size_text(a.size)).into();
    let failed = match &state {
        Some(Download::Failed(why)) if saving => Some(failure_text(*why)),
        Some(Download::Failed(_)) => Some(Text::new(Key::VideoFailed)),
        _ => None,
    };
    let on_play = a.clone();
    let group: SharedString = format!("video-{row}-{ix}").into();
    poster_box(a, cx)
        .group(group.clone())
        .debug_selector(move || format!("video-poster-{row}-{ix}"))
        .child(
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    over_picture_button(div().id(id("play")), cx)
                        .debug_selector(move || format!("video-play-{row}-{ix}"))
                        .h(px(48.))
                        .min_w(px(48.))
                        .px(t.space.s2)
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .tooltip(owncord_ui::kit::tooltip(
                            Text::new(Key::VideoOpen).resolve(),
                        ))
                        .on_click(move |_, _, cx| {
                            Downloads::open(session, &on_play, cx);
                        })
                        .child(center),
                ),
        )
        .child(save_button(
            session,
            a,
            (row, ix),
            state.as_ref(),
            group,
            cx,
        ))
        .child(
            div()
                .absolute()
                .left(px(8.))
                .bottom(px(8.))
                .max_w(relative(0.8))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    over_picture(div(), cx)
                        .debug_selector(move || format!("video-label-{row}-{ix}"))
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(t.radius.sm)
                        .text_size(t.text.xs)
                        .truncate()
                        .text_ellipsis_middle()
                        .child(UserText::new(label).0),
                )
                .when_some(failed, |d, failed| {
                    d.child(
                        over_picture(div(), cx)
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(t.radius.sm)
                            .text_size(t.text.xs)
                            .child(failed.resolve()),
                    )
                }),
        )
        .into_any_element()
}

/// The poster's download button: seen under the pointer on the poster
/// `group` or with the focus on it, and always while the file downloads, when
/// it stops that.
fn save_button(
    session: SessionId,
    a: &Attachment,
    (row, ix): (usize, usize),
    state: Option<&Download>,
    group: SharedString,
    cx: &App,
) -> AnyElement {
    let id = ElementId::NamedInteger(format!("video-save-{ix}").into(), row as u64);
    let corner = div().absolute().top(px(8.)).right(px(8.));
    let on_save = a.clone();
    if matches!(state, Some(Download::Running { .. })) {
        let button = download_button((id, Key::Download), (session, &a.id), state, move |cx| {
            Downloads::save(session, &on_save, cx);
        });
        return corner.child(button).into_any_element();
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
        .opacity(0.)
        .group_hover(group, |s| s.opacity(1.))
        .focus_visible(move |s| s.opacity(1.).shadow(ring))
        .tooltip(owncord_ui::kit::tooltip(Text::new(Key::Download).resolve()))
        .on_click(move |_, _, cx| Downloads::save(session, &on_save, cx))
        .child(icon(IconName::Download).size(px(16.)));
    corner.child(button).into_any_element()
}
