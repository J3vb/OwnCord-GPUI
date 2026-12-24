//! A voice message (UI-102): a round play button, how loud it is as bars
//! that fill while it plays, the time that is left, the speed and a download
//! button. The bars come with the message: nothing is downloaded before the
//! first play. A press or a drag on them moves to that place.
//!
//! The rules are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice-messages/player.ts`.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, ElementId, InteractiveElement as _, IntoElement as _, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, canvas, div, prelude::FluentBuilder as _, px,
    relative,
};
use owncord_client::clips::{Speed, VoiceClip};
use owncord_client::types::{Attachment, SessionId};
use owncord_services::clips::{ClipView, Clips, VoiceView};
use owncord_services::downloads::{Download, Downloads, failure_text};
use owncord_ui::kit::{IconName, icon, spinner_of, tooltip};
use owncord_ui::{Button, Key, Text, Theme, pressable};
use owncord_viewmodel::files::clip_time;
use owncord_viewmodel::media_layout::MAX_WIDTH;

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

/// The card of the voice message `a`, file `ix` of `row`.
pub(crate) fn card(
    session: SessionId,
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
    let loading = matches!(state, ClipView::Loading);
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
                        .on_click(move |_, _, cx| Clips::toggle(session, &on_play, cx))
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
                        .child(
                            pressable(div().id(id("speed")), cx)
                                .debug_selector(move || format!("voice-speed-{row}-{ix}"))
                                .px(px(6.))
                                .border_1()
                                .border_color(c.border_control)
                                .rounded(t.radius.sm)
                                .cursor_pointer()
                                .hover(move |s| s.bg(c.bg_hover))
                                .tooltip(tooltip(Text::new(Key::VoiceMessageSpeed).resolve()))
                                .on_click(move |_, _, cx| {
                                    Clips::next_speed(session, &clip_id, cx);
                                })
                                .child(speed_text(speed)),
                        )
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
        .child(
            Button::icon(id("save"), IconName::Download, Text::new(Key::Download))
                .loading(matches!(saving, Some(Download::Running { .. })))
                .on_click(move |_, cx| Downloads::save(session, &on_save, cx)),
        )
        .into_any_element()
}

/// The bars, filled up to `at`. Their bounds come from a canvas painted with
/// them, since a press gives only the window position.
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
    let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
    let (painted, pressed, dragged) = (Rc::clone(&bounds), Rc::clone(&bounds), bounds);
    let on_drag = Arc::clone(&id);
    let go = move |b: Bounds<Pixels>, x: Pixels, id: &str, cx: &mut App| {
        if b.size.width > px(0.) {
            Clips::seek_voice(session, id, (x - b.origin.x) / b.size.width, cx);
        }
    };
    let filled = (at * clip.bars.len() as f32).round() as usize;
    let bars = clip.bars.iter().enumerate().map(move |(i, level)| {
        div()
            .flex_1()
            .h(relative(0.12 + level.clamp(0., 1.) * 0.88))
            .rounded(px(1.))
            .bg(if i < filled { played } else { rest })
    });
    div()
        .id(ElementId::NamedInteger(
            format!("voice-wave-{ix}").into(),
            row as u64,
        ))
        .debug_selector(move || format!("voice-wave-{row}-{ix}"))
        .relative()
        .h(px(WAVE_H))
        .w_full()
        .flex()
        .items_center()
        .gap(px(2.))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
            go(pressed.get(), e.position.x, &id, cx);
            // A drag here moves through the message, it selects no text.
            cx.stop_propagation();
        })
        .on_mouse_move(move |e: &MouseMoveEvent, _, cx| {
            if e.pressed_button == Some(MouseButton::Left) {
                go(dragged.get(), e.position.x, &on_drag, cx);
            }
        })
        .children(bars)
        .child(
            canvas(move |b, _, _| painted.set(b), |_, (), _, _| {})
                .absolute()
                .size_full(),
        )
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
}
