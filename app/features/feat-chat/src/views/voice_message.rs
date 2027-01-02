//! A voice message (UI-102): a round play button, how loud it is as bars
//! that fill while it plays, the time that is left, the speed and a download
//! button. The bars come with the message: nothing is downloaded before the
//! first play. A press or a drag on them moves to that place.
//!
//! The rules are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice-messages/player.ts`.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, canvas, div, fill, point,
    prelude::FluentBuilder as _, px, size,
};
use owncord_client::clips::{Speed, VoiceClip, loudest};
use owncord_client::types::{Attachment, SessionId};
use owncord_services::clips::{ClipPlace, ClipView, Clips, VoiceView};
use owncord_services::downloads::{Download, Downloads, failure_text};
use owncord_ui::kit::{IconName, icon, spinner_of, tooltip};
use owncord_ui::{Key, Text, Theme, pressable};
use owncord_viewmodel::files::clip_time;
use owncord_viewmodel::media_layout::MAX_WIDTH;

use super::files::download_button;
use super::press_bar::press_bar;
use owncord_ui::finger::finger_drags;

const WAVE_H: f32 = 32.;

fn speed_text(speed: Speed) -> &'static str {
    match speed {
        Speed::Normal => "1x",
        Speed::Faster => "1.5x",
        Speed::Double => "2x",
    }
}

/// The time left in whole seconds, rounded up: the whole length before the
/// first play, 0:00 only at the end.
fn time_left(length: Duration, at: f32) -> String {
    let left = length.as_secs_f32() * (1. - at.clamp(0., 1.));
    clip_time(Duration::from_secs(left.ceil() as u64))
}

/// How fast it plays; a press takes the next speed.
fn speed_button(
    session: SessionId,
    clip_id: Arc<str>,
    speed: Speed,
    (row, ix): (usize, usize),
    cx: &App,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    pressable(
        div().id(ElementId::NamedInteger(
            format!("voice-speed-{ix}").into(),
            row as u64,
        )),
        cx,
    )
    .debug_selector(move || format!("voice-speed-{row}-{ix}"))
    .px(px(6.))
    .border_1()
    .border_color(c.border_control)
    .rounded(t.radius.sm)
    .cursor_pointer()
    .hover(move |s| s.bg(c.bg_hover))
    .tooltip(tooltip(
        Text::new(Key::VoiceMessageSpeed)
            .arg("speed", speed_text(speed))
            .resolve(),
    ))
    .on_click(move |_, _, cx| {
        Clips::next_speed(session, &clip_id, cx);
    })
    .child(speed_text(speed))
}

/// The card of the voice message `a`, file `ix` of `row`.
pub(crate) fn card(
    (session, place): (SessionId, Option<ClipPlace>),
    a: &Attachment,
    clip: &VoiceClip,
    (row, ix): (usize, usize),
    cx: &App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let VoiceView { state, at, speed } = Clips::voice(session, &a.id, cx);
    let saving = Downloads::state(session, &a.id, cx);
    let id = |part: &str| ElementId::NamedInteger(format!("voice-{part}-{ix}").into(), row as u64);
    let playing = matches!(&state, ClipView::Active { head, .. } if head.is_playing());
    let loading = matches!(state, ClipView::Loading(_));
    let shape = |name| icon(name).size(px(18.)).into_any_element();
    let (glyph, label) = match (loading, playing) {
        (true, _) => (
            spinner_of(px(18.)).into_any_element(),
            Key::VoiceMessageLoading,
        ),
        (_, true) => (shape(IconName::Pause), Key::VoiceMessagePause),
        _ => (shape(IconName::Play), Key::VoiceMessagePlay),
    };
    let problem = match (&state, &saving) {
        (ClipView::Failed, _) => Some(Text::new(Key::VoiceMessageFailed)),
        (_, Some(Download::Failed(why))) => Some(failure_text(*why)),
        _ => None,
    };
    let (on_play, on_save) = (a.clone(), a.clone());
    let clip_id: Arc<str> = Arc::from(a.id.as_str());
    div()
        .debug_selector(move || format!("voice-message-{row}-{ix}"))
        .w_full()
        .max_w(px(MAX_WIDTH))
        .flex()
        .items_center()
        .gap(t.space.s3)
        .px(t.space.s3)
        .py(px(10.))
        .bg(c.bg_secondary)
        .border_1()
        .border_color(c.border)
        .rounded(t.radius.md)
        .child(
            div()
                .id(id("play"))
                .debug_selector(move || format!("voice-play-{row}-{ix}"))
                .flex_none()
                .size(px(36.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(c.accent)
                .text_color(c.on_accent)
                .tooltip(tooltip(Text::new(label).resolve()))
                .when(loading, |d| d.opacity(0.6))
                .when(!loading, |d| {
                    pressable(d, cx)
                        .cursor_pointer()
                        .on_click(move |_, _, cx| Clips::toggle(session, &on_play, place, cx))
                })
                .child(glyph),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(wave(session, Arc::clone(&clip_id), clip, at, (row, ix), cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(t.space.s2)
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(
                            div()
                                .debug_selector(move || format!("voice-time-{row}-{ix}"))
                                .min_w(px(28.))
                                .child(SharedString::from(time_left(clip.length, at))),
                        )
                        .child(speed_button(session, clip_id, speed, (row, ix), cx))
                        .children(problem.map(|p| {
                            div()
                                .debug_selector(move || format!("voice-problem-{row}-{ix}"))
                                .min_w_0()
                                .truncate()
                                .text_color(c.text_danger)
                                .child(p.resolve())
                        })),
                ),
        )
        .child(download_button(
            (id("save"), Key::Download),
            (session, &a.id),
            saving.as_ref(),
            move |cx| Downloads::save(session, &on_save, cx),
        ))
        .into_any_element()
}

/// A bar and the gap after it.
const BAR_STEP: f32 = 4.;
const BAR_GAP: f32 = 2.;

/// As many bars of `levels` as fit in `width`, each the loudest of the ones
/// it stands for, and how wide one is.
fn fitting(levels: &[f32], width: f32) -> (Vec<f32>, f32) {
    let room = ((width + BAR_GAP) / BAR_STEP).max(0.) as usize;
    let count = levels.len().min(room);
    let bar = (width + BAR_GAP) / count.max(1) as f32 - BAR_GAP;
    (loudest(levels, count), bar)
}

/// The bars, filled up to `at`.
fn wave(
    session: SessionId,
    id: Arc<str>,
    clip: &VoiceClip,
    at: f32,
    (row, ix): (usize, usize),
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let (played, rest) = (t.colors.accent, t.colors.text_muted);
    let levels = clip.bars.clone();
    let bars = canvas(
        |_, _, _| (),
        move |area, (), window, _| {
            let (bars, wide) = fitting(&levels, area.size.width.as_f32());
            let filled = (at * bars.len() as f32).round() as usize;
            for (i, level) in bars.into_iter().enumerate() {
                let high = WAVE_H * (0.12 + level.clamp(0., 1.) * 0.88);
                let at = point(
                    area.left() + px(i as f32 * (wide + BAR_GAP)),
                    area.top() + px((WAVE_H - high) / 2.),
                );
                let color = if i < filled { played } else { rest };
                let bar = Bounds::new(at, size(px(wide), px(high)));
                window.paint_quad(fill(bar, color).corner_radii(px(1.)));
            }
        },
    );
    div()
        .id(ElementId::NamedInteger(
            format!("voice-wave-{ix}").into(),
            row as u64,
        ))
        .debug_selector(move || format!("voice-wave-{row}-{ix}"))
        .relative()
        .h(px(WAVE_H))
        .w_full()
        .cursor_pointer()
        .child(bars.absolute().size_full())
        // A drag here moves through the message.
        .child(finger_drags())
        .child(press_bar(move |at, cx| {
            Clips::seek_voice(session, &id, at, cx);
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_left_rounds_up_and_ends_at_zero() {
        let length = Duration::from_millis(61_200);
        assert_eq!(time_left(length, 0.), "1:02");
        assert_eq!(time_left(length, 0.5), "0:31");
        assert_eq!(time_left(length, 1.), "0:00");
    }

    #[test]
    fn a_narrow_chat_shows_as_many_bars_as_fit() {
        let mut levels = vec![0.2; 64];
        levels[10] = 0.9;
        let (bars, wide) = fitting(&levels, 84.);
        assert!(bars.len() >= 15 && wide >= 1., "{} of {wide}", bars.len());
        assert_eq!(bars.iter().filter(|b| **b == 0.9).count(), 1, "the loudest");
        assert_eq!(fitting(&levels, 300.).0, levels, "all in a wide one");
        assert!(fitting(&levels, 0.).0.is_empty() && fitting(&[], 84.).0.is_empty());
    }
}
