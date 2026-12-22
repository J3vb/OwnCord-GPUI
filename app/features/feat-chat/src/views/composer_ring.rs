//! The ring at the end of a message box (UI-52): how long slow mode still
//! holds the viewer back, or how many characters are left. Its own view, so
//! the once-a-second countdown redraws only the ring.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, px,
};
use owncord_client::types::{ChannelId, MAX_MESSAGE_CHARS, SessionId};
use owncord_ui::components::{RingTone, progress_ring};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::ViewModels;

use super::offline::seconds_left;

/// The count shows once this few characters are left (the current client's
/// `COUNTER_FROM_REMAINING`).
const COUNT_FROM: i64 = 200;

/// What the ring shows.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shown {
    /// Slow mode: the seconds left of a wait of so many.
    Slow { left: Duration, every: Duration },
    /// Characters left, negative over the limit.
    Room(i64),
}

/// The ring of one message box.
pub struct ComposerRing {
    models: Entity<ViewModels>,
    /// Whose slow mode counts: a channel of the tree, so never a DM's or a
    /// thread's.
    channel: Option<(SessionId, ChannelId)>,
    /// Characters left for the text in the box.
    room: i64,
    /// Enter was pressed on a text that is too long, and it still is.
    refused: bool,
    tick: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

fn limit() -> i64 {
    i64::try_from(MAX_MESSAGE_CHARS).unwrap_or(i64::MAX)
}

fn room(text: &str) -> i64 {
    limit().saturating_sub(i64::try_from(text.chars().count()).unwrap_or(i64::MAX))
}

/// The count as it fits in the ring: "142", "-318", "-2k".
fn count_label(room: i64) -> String {
    if room > -1000 {
        room.to_string()
    } else {
        format!("-{}k", (-room / 1000).min(999))
    }
}

/// The wait as it fits in the ring: "7s", "5m", "2h", never less than what
/// is left.
fn wait_label(secs: u64) -> String {
    match secs {
        0..100 => format!("{secs}s"),
        100..3600 => format!("{}m", secs.div_ceil(60)),
        _ => format!("{}h", secs.div_ceil(3600)),
    }
}

/// "318 characters too long."
fn too_long(over: i64) -> Text {
    if over == 1 {
        Text::new(Key::ComposerTooLongOne)
    } else {
        Text::new(Key::ComposerTooLong).arg("count", over.to_string())
    }
}

impl ComposerRing {
    pub(crate) fn new(models: Entity<ViewModels>, cx: &mut Context<Self>) -> Self {
        let m = models.read(cx);
        let (activity, tree) = (m.activity.clone(), m.tree.clone());
        let subs = vec![
            cx.observe(&activity, |this, _, cx| this.moved(cx)),
            cx.observe(&tree, |this, _, cx| this.moved(cx)),
        ];
        Self {
            models,
            channel: None,
            room: limit(),
            refused: false,
            tick: None,
            _subscriptions: subs,
        }
    }

    fn moved(&mut self, cx: &mut Context<Self>) {
        if self.channel.is_some() {
            cx.notify();
        }
    }

    /// The box writes to `channel` now.
    pub(crate) fn set_channel(
        &mut self,
        channel: Option<(SessionId, ChannelId)>,
        cx: &mut Context<Self>,
    ) {
        self.channel = channel;
        self.refused = false;
        cx.notify();
    }

    /// The box holds `text`, as it would be sent. Returns whether the line
    /// over the box ([`Self::bar`]) changed.
    pub(crate) fn typed(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let next = room(text);
        if next == self.room {
            return false;
        }
        self.room = next;
        cx.notify();
        let was = self.refused;
        self.refused &= next < 0;
        was
    }

    /// The view emptied the box, which it does not report as a change.
    pub(crate) fn cleared(&mut self, cx: &mut Context<Self>) {
        self.typed("", cx);
    }

    /// Whether `text` may go now. One that is too long gets the line over
    /// the box.
    pub(crate) fn may_send(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        self.typed(text, cx);
        self.refused = self.room < 0;
        !self.refused && self.slow(Instant::now(), cx).is_none()
    }

    /// How long slow mode still holds the viewer back, of how long.
    fn slow(&self, now: Instant, cx: &App) -> Option<(Duration, Duration)> {
        let (session, channel) = self.channel?;
        let m = self.models.read(cx);
        let tree = m.tree.read(cx);
        if tree.session() != Some(session) {
            return None;
        }
        let every = tree.channel(channel)?.slow_mode()?;
        let since = m.activity.read(cx).slow_since(session, channel)?;
        let left = every.checked_sub(now.saturating_duration_since(since))?;
        (!left.is_zero()).then_some((left, every))
    }

    fn shown(&self, now: Instant, cx: &App) -> Option<Shown> {
        // Over the limit, waiting does not help.
        if self.room < 0 {
            return Some(Shown::Room(self.room));
        }
        if let Some((left, every)) = self.slow(now, cx) {
            return Some(Shown::Slow { left, every });
        }
        (self.room <= COUNT_FROM).then_some(Shown::Room(self.room))
    }

    /// The text in the ring (tests).
    pub fn label(&self, cx: &App) -> Option<String> {
        let now = Instant::now();
        self.shown(now, cx).map(|s| match s {
            Shown::Slow { left, .. } => wait_label(seconds_left(now + left, now)),
            Shown::Room(n) => count_label(n),
        })
    }

    /// The line over the box after Enter on a text that is too long.
    pub(crate) fn bar(&self, cx: &App) -> Option<AnyElement> {
        if !self.refused {
            return None;
        }
        let t = *Theme::of(cx);
        let c = t.colors;
        Some(
            div()
                .debug_selector(|| "composer-too-long".into())
                .flex()
                .items_center()
                .gap(t.space.s2)
                .h(px(36.))
                .px(t.space.s3)
                .rounded_t(t.radius.lg)
                .border_1()
                .border_b_0()
                .border_color(c.red.opacity(0.4))
                .bg(c.red.opacity(0.16))
                .text_size(t.text.sm)
                .text_color(c.text_normal)
                .child(icon(IconName::FileText).text_color(c.red))
                .child(too_long(-self.room).resolve())
                .into_any_element(),
        )
    }

    /// Redraws when the shown second changes; nothing ticks otherwise.
    fn schedule_tick(&mut self, left: Duration, cx: &mut Context<Self>) {
        let into_second = Duration::from_nanos(u64::from(left.subsec_nanos()));
        let wait = if into_second.is_zero() {
            Duration::from_secs(1)
        } else {
            into_second
        };
        self.tick = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            drop(this.update(cx, |_, cx| cx.notify()));
        }));
    }
}

impl Render for ComposerRing {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let shown = self.shown(now, cx);
        self.tick = None;
        let (fill, label, tone, hint) = match shown {
            None => return div().into_any_element(),
            Some(Shown::Slow { left, every }) => {
                self.schedule_tick(left, cx);
                (
                    left.as_secs_f32() / every.as_secs_f32(),
                    wait_label(seconds_left(now + left, now)),
                    RingTone::Accent,
                    Text::new(Key::ComposerSlowMode).arg("seconds", every.as_secs().to_string()),
                )
            }
            Some(Shown::Room(n)) if n < 0 => (1., count_label(n), RingTone::Danger, too_long(-n)),
            Some(Shown::Room(n)) => (
                1. - n as f32 / MAX_MESSAGE_CHARS as f32,
                count_label(n),
                RingTone::Accent,
                Text::new(Key::ComposerRoom).arg("count", n.to_string()),
            ),
        };
        div()
            .id("composer-ring")
            .debug_selector(|| "composer-ring".into())
            .tooltip(tooltip(hint.resolve()))
            .child(progress_ring(fill, label.into(), tone, Theme::of(cx)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_labels_fit_in_the_ring() {
        for (n, label) in [
            (200, "200"),
            (0, "0"),
            (-999, "-999"),
            (-1000, "-1k"),
            (-2999, "-2k"),
        ] {
            assert_eq!(count_label(n), label);
        }
        for (s, label) in [
            (1, "1s"),
            (99, "99s"),
            (100, "2m"),
            (3600, "1h"),
            (21_600, "6h"),
        ] {
            assert_eq!(wait_label(s), label);
        }
    }

    #[test]
    fn characters_are_counted_and_not_bytes() {
        assert_eq!(room(&"\u{e9}".repeat(3990)), 10);
        assert_eq!(room(&"a".repeat(4318)), -318);
    }
}
