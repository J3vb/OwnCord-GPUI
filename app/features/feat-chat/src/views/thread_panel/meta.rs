//! How a thread is told of: how many messages, how long ago, and the chip
//! under its starter message, as the current client's `threadChip.ts` and
//! `threadAgo.ts` (J3vb/OwnCord).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use owncord_client::types::MessageRow;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme, pressable, streamer};
use owncord_viewmodel::{now_unix, parse_rfc3339};

use crate::views::messages::RowContext;
use crate::views::rich::relative_lasts;

/// An exact count goes up to this many messages, then "50+".
const COUNT_CAP: u32 = 50;

/// "No messages yet", "1 message", "12 messages", "50+ messages".
pub(crate) fn count_label(n: u32) -> SharedString {
    match n {
        0 => Text::new(Key::ThreadNoMessages),
        1 => Text::new(Key::ThreadMessageOne),
        n if n > COUNT_CAP => Text::new(Key::ThreadMessagesCapped).arg("n", COUNT_CAP.to_string()),
        n => Text::new(Key::ThreadMessages).arg("n", n.to_string()),
    }
    .resolve()
}

/// "just now", "3 min ago", "5 h ago", "2 d ago".
pub(crate) fn ago(unix: i64, now: i64) -> SharedString {
    let elapsed = now.saturating_sub(unix).max(0);
    let (key, n) = match elapsed {
        ..60 => return Text::new(Key::ThreadAgoNow).resolve(),
        60..3_600 => (Key::ThreadAgoMinutes, elapsed / 60),
        3_600..86_400 => (Key::ThreadAgoHours, elapsed / 3_600),
        _ => (Key::ThreadAgoDays, elapsed / 86_400),
    };
    Text::new(key).arg("n", n.to_string()).resolve()
}

/// The chip under a starter message: the thread's name, its messages and
/// when the last one came. A press opens the thread. `None` when the row
/// starts no known thread.
pub(crate) fn thread_chip(
    row: &MessageRow,
    ix: usize,
    ctx: &RowContext,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    let id = row.thread?;
    let models = &ctx.models;
    let thread = (models.read(cx).threads.read(cx).get(ctx.session, id))?.clone();
    let t = *Theme::of(cx);
    let c = t.colors;
    let last = (thread.last_message_at.as_deref()).unwrap_or(&thread.created_at);
    let when = parse_rfc3339(last).map(|unix| {
        let now = now_unix();
        if let Some(wait) = relative_lasts(unix, now) {
            ctx.clock.redraw_in(wait, window.current_view(), cx);
        }
        ago(unix, now)
    });
    let models = models.clone();
    Some(
        pressable(div().id(("thread-chip", ix)), cx)
            .debug_selector(move || format!("thread-chip-{ix}"))
            .mt(t.space.s1)
            .px(px(8.))
            .py(px(3.))
            .flex()
            .items_center()
            .gap(px(6.))
            .max_w_full()
            .w_auto()
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.border)
            .bg(c.bg_secondary)
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .cursor_pointer()
            .hover(move |s| s.text_color(c.text_normal))
            .when(thread.archived, |d| d.opacity(0.8))
            .child(icon(IconName::MessageSquare).flex_none().size(px(14.)))
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.accent_text)
                    .truncate()
                    .child(streamer::line(&thread.name, cx).0),
            )
            .child(div().flex_none().child(count_label(thread.replies())))
            .children(when.map(|when| div().flex_none().child(when)))
            .when(thread.archived, |d| {
                d.child(
                    div()
                        .id(("thread-chip-archived", ix))
                        .debug_selector(move || format!("thread-chip-archived-{ix}"))
                        .flex_none()
                        .tooltip(tooltip(Text::new(Key::ThreadArchived).resolve()))
                        .child(icon(IconName::Archive).size(px(14.))),
                )
            })
            .on_click(move |_, _, cx| {
                let navigator = models.read(cx).navigator.clone();
                navigator.update(cx, |n, cx| {
                    if n.open_thread(id) {
                        cx.notify();
                    }
                });
            })
            .into_any_element(),
    )
}
