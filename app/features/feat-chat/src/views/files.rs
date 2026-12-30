//! A message's files (UI-19): a 420 px card per file with its type icon,
//! the name (a click saves it), the size and a download button. An audio
//! clip's card adds a player row: play or pause, the time, a seek bar, a
//! mute toggle and a volume bar. A video plays in its message ([`video`]).
//! One marked as a spoiler stays under a cover until the reader clicks it;
//! the card of any other marked file says so (D-492). A voice message has a
//! card of its own (`voice_message`).

use std::sync::Arc;

use gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::clips::voice_clip;
use owncord_client::downloads::shown_file_name;
use owncord_client::types::{Attachment, SessionId};
use owncord_client::uploads::is_spoiler_name;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, Key, Text, Theme, UserText, file_icon};
use owncord_viewmodel::files::{clip_time, is_video, kind, plays_inline, size_text};
use owncord_viewmodel::media_layout::{self, MAX_WIDTH};

use super::pictures::Reveal;
use super::press_bar::{BarColors, bar};
use super::{video, voice_message};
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
        } else {
            video::card((session, place), a, (row, ix), cover(a), cx)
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
    bar(
        name("seek", (row, ix)),
        fraction,
        own(cx),
        active.then_some(seek),
    )
    .flex_1()
    .min_w(px(40.))
    .into_any_element()
}

/// How loud clips play: a click or a drag sets it.
fn volume_bar(at: (usize, usize), cx: &App) -> AnyElement {
    bar(
        name("volume", at),
        Clips::volume(cx),
        own(cx),
        Some(set_volume),
    )
    .flex_none()
    .w(px(56.))
    .into_any_element()
}

/// Plays clips as loud as a press on a bar asks.
pub(super) fn set_volume(volume: f32, cx: &mut App) {
    // The last pixels are silence: the very edge is hard to hit.
    Clips::set_volume(if volume < 0.04 { 0. } else { volume }, cx);
}

fn name(part: &str, (row, ix): (usize, usize)) -> String {
    format!("clip-{part}-{row}-{ix}")
}

/// The colors of a bar on a card.
fn own(cx: &App) -> BarColors {
    let c = Theme::of(cx).colors;
    BarColors {
        all: c.bg_active,
        done: c.accent,
    }
}
