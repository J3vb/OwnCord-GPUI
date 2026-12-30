//! A message's files (UI-19): a 420 px card per file with its type icon,
//! the name (a click saves it), the size and a download button. An audio
//! clip's card adds a player row: play or pause, the time, a seek bar, a
//! mute toggle and a volume bar. A video shows as a 16:9 poster with a round
//! play button that opens it in the system's player (O-05, D-157) and a name
//! and size label; there is no decoder for a real frame. A
//! video marked as a spoiler stays under a cover until the reader clicks it;
//! the card of any other marked file says so (D-492). A voice message has a
//! card of its own (`voice_message`).

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, div, px, relative,
};
use owncord_client::clips::voice_clip;
use owncord_client::downloads::shown_file_name;
use owncord_client::types::{Attachment, SessionId};
use owncord_client::uploads::is_spoiler_name;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{
    Button, Key, Text, Theme, UserText, file_icon, over_picture, over_picture_button,
};
use owncord_viewmodel::files::{clip_time, is_video, kind, plays_inline, size_text};
use owncord_viewmodel::media_layout::{self, MAX_WIDTH};

use super::pictures::{Reveal, spoiler_cover};
use super::press_bar::press_bar;
use super::voice_message;
use owncord_services::clips::{ClipPlace, ClipView, Clips, Rest};
use owncord_services::downloads::{Download, Downloads, failure_text};

/// The file cards of a row, or `None` when it has only pictures or none.
/// `cover` gives what reveals a file while it is a covered spoiler.
pub(crate) fn cards(
    session: SessionId,
    place: Option<ClipPlace>,
    row: usize,
    attachments: &Arc<[Attachment]>,
    cover: &dyn Fn(&Attachment) -> Option<Reveal>,
    cx: &mut App,
) -> Option<AnyElement> {
    let files: Vec<&Attachment> = attachments
        .iter()
        .filter(|a| !media_layout::is_picture(a))
        .collect();
    if files.is_empty() {
        return None;
    }
    let mut out = div().flex().flex_col().gap(px(4.)).mt(px(4.));
    for (ix, a) in files.into_iter().enumerate() {
        out = out.child(if let Some(clip) = voice_clip(a) {
            voice_message::card((session, place), a, &clip, (row, ix), cx)
        } else if !is_video(a) {
            card((session, place), a, (row, ix), cx)
        } else if let Some(reveal) = cover(a) {
            covered_poster(a, (row, ix), reveal, cx)
        } else {
            poster(session, a, (row, ix), cx)
        });
    }
    Some(out.into_any_element())
}

fn card(
    (session, place): (SessionId, Option<ClipPlace>),
    a: &Attachment,
    (row, ix): (usize, usize),
    cx: &mut App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let state = Downloads::state(session, &a.id, cx);
    let detail: SharedString = match &state {
        Some(d @ Download::Running { .. }) => Text::new(Key::Downloading)
            .arg("percent", d.percent().unwrap_or(0).to_string())
            .resolve(),
        Some(Download::Failed(why)) => failure_text(*why).resolve(),
        None if is_spoiler_name(&a.filename) => {
            let mark = Text::new(Key::PictureSpoiler).resolve();
            format!("{} · {mark}", size_text(a.size)).into()
        }
        None => size_text(a.size).into(),
    };
    let failed = matches!(state, Some(Download::Failed(_)));
    let running = matches!(state, Some(Download::Running { .. }));
    let id = |part: &str| ElementId::NamedInteger(format!("file-{part}-{ix}").into(), row as u64);
    let on_name = a.clone();
    let on_button = a.clone();
    let head = div()
        .w_full()
        .flex()
        .items_center()
        .gap(t.space.s3)
        .child(
            icon(file_icon(kind(a)))
                .size(px(28.))
                .text_color(c.text_link),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id(id("name"))
                        .debug_selector(move || format!("file-name-{row}-{ix}"))
                        // The end says what kind of file it is.
                        .truncate()
                        .text_ellipsis_middle()
                        .text_color(c.text_link)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .tooltip(owncord_ui::kit::tooltip(Text::new(Key::Download).resolve()))
                        .on_click(move |_, _, cx| Downloads::save(session, &on_name, cx))
                        .child(UserText::new(shown_file_name(&a.filename)).0),
                )
                .child(
                    div()
                        .text_size(t.text.xs)
                        .text_color(if failed { c.text_danger } else { c.text_muted })
                        .child(detail),
                ),
        )
        .child(
            Button::icon(id("download"), IconName::Download, Text::new(Key::Download))
                .loading(running)
                .on_click(move |_, cx| Downloads::save(session, &on_button, cx)),
        );
    let player = plays_inline(a).then(|| player((session, place), a, (row, ix), cx));
    div()
        .debug_selector(move || format!("file-card-{row}-{ix}"))
        .w_full()
        .max_w(px(MAX_WIDTH))
        .flex()
        .flex_col()
        .gap(t.space.s2)
        .px(t.space.s3)
        .py(px(10.))
        .bg(c.bg_secondary)
        .border_1()
        .border_color(c.border)
        .rounded(t.radius.md)
        .child(head)
        .children(player)
        .into_any_element()
}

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
fn covered_poster(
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
fn poster(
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
        .child(save_button(session, a, (row, ix), group, cx))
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

/// The poster's save button, seen under the pointer on the poster `group` or
/// with the focus on it.
fn save_button(
    session: SessionId,
    a: &Attachment,
    (row, ix): (usize, usize),
    group: SharedString,
    cx: &App,
) -> Stateful<Div> {
    let id = ElementId::NamedInteger(format!("video-save-{ix}").into(), row as u64);
    let ring = owncord_ui::focus_ring(cx);
    let on_save = a.clone();
    over_picture_button(div().id(id), cx)
        .debug_selector(move || format!("video-save-{row}-{ix}"))
        .absolute()
        .top(px(8.))
        .right(px(8.))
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
        .child(icon(IconName::Download).size(px(16.)))
}

/// The player row of an audio clip's card.
fn player(
    (session, place): (SessionId, Option<ClipPlace>),
    a: &Attachment,
    (row, ix): (usize, usize),
    cx: &mut App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let state = Clips::state(session, &a.id, cx);
    let muted = Clips::muted(cx);
    let id = |part: &str| ElementId::NamedInteger(format!("clip-{part}-{ix}").into(), row as u64);
    let (playing, fraction, time): (bool, f32, SharedString) = match &state {
        ClipView::Active { head, length } | ClipView::Loading(Some(Rest { head, length })) => (
            head.is_playing(),
            head.fraction(),
            format!("{} / {}", clip_time(head.position()), clip_time(*length)).into(),
        ),
        ClipView::Failed => (false, 0., Text::new(Key::ClipFailed).resolve()),
        ClipView::Idle | ClipView::Loading(None) => (false, 0., "0:00".into()),
    };
    let (play_icon, play_label) = if playing {
        (IconName::Pause, Key::ClipPause)
    } else {
        (IconName::Play, Key::ClipPlay)
    };
    let (mute_icon, mute_label) = if muted {
        (IconName::VolumeX, Key::ClipUnmute)
    } else {
        (IconName::Volume2, Key::ClipMute)
    };
    let on_play = a.clone();
    let active = matches!(state, ClipView::Active { .. });
    let failed = matches!(state, ClipView::Failed);
    div()
        .debug_selector(move || format!("clip-player-{row}-{ix}"))
        .flex()
        .items_center()
        .gap(t.space.s2)
        .px(t.space.s2)
        .py(px(4.))
        .bg(c.bg_tertiary)
        .rounded(t.radius.sm)
        .child(
            Button::icon(id("play"), play_icon, Text::new(play_label))
                .loading(matches!(state, ClipView::Loading(_)))
                .on_click(move |_, cx| Clips::toggle(session, &on_play, place, cx)),
        )
        .child(
            div()
                .debug_selector(move || format!("clip-time-{row}-{ix}"))
                .flex_none()
                .text_size(t.text.xs)
                .text_color(if failed { c.text_danger } else { c.text_muted })
                .child(time),
        )
        .child(seek_bar(session, &a.id, active, fraction, (row, ix), cx))
        .child(
            Button::icon(id("mute"), mute_icon, Text::new(mute_label))
                .on_click(move |_, cx| Clips::toggle_mute(cx)),
        )
        .child(volume_bar((row, ix), cx))
        .into_any_element()
}

/// The seek bar: a click jumps there while the clip is loaded.
fn seek_bar(
    session: SessionId,
    id: &str,
    active: bool,
    fraction: f32,
    (row, ix): (usize, usize),
    cx: &App,
) -> AnyElement {
    let clip: Arc<str> = Arc::from(id);
    let seek = move |f: f32, cx: &mut App| Clips::seek(session, &clip, f, cx);
    track("seek", fraction, (row, ix), active.then_some(seek), cx)
        .flex_1()
        .min_w(px(40.))
        .into_any_element()
}

/// How loud clips play: a click or a drag sets it.
fn volume_bar(at: (usize, usize), cx: &App) -> AnyElement {
    let set = |f: f32, cx: &mut App| {
        // The last pixels are silence: the very edge is hard to hit.
        Clips::set_volume(if f < 0.04 { 0. } else { f }, cx);
    };
    track("volume", Clips::volume(cx), at, Some(set), cx)
        .flex_none()
        .w(px(56.))
        .into_any_element()
}

/// A thin bar filled up to `fraction`. A press on it, or a drag along it,
/// calls `set` with the place, 0 to 1.
fn track(
    name: &'static str,
    fraction: f32,
    (row, ix): (usize, usize),
    set: Option<impl Fn(f32, &mut App) + 'static>,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = *Theme::of(cx);
    let c = t.colors;
    div()
        .id(ElementId::NamedInteger(
            format!("clip-{name}-{ix}").into(),
            row as u64,
        ))
        .debug_selector(move || format!("clip-{name}-{row}-{ix}"))
        .relative()
        .h(px(16.))
        .flex()
        .items_center()
        .child(
            div()
                .relative()
                .w_full()
                .h(px(4.))
                .rounded(px(2.))
                .bg(c.bg_active)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .h_full()
                        .w(relative(fraction.clamp(0., 1.)))
                        .rounded(px(2.))
                        .bg(c.accent),
                ),
        )
        .when_some(set, |d, set| d.cursor_pointer().child(press_bar(set)))
}
