//! The ring at the end of a message box (UI-52): how long slow mode still
//! holds the viewer back, or how many characters are left. Its own view: the
//! once-a-second countdown leaves the cached parts alone (G-781).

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
use owncord_viewmodel::slash::SlashCommand;

use super::edit_channel::slow_label;
use super::offline::seconds_left;
use crate::SendRejected;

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

/// Why a text did not go when Enter was pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    /// It is too long, and it still is.
    TooLong,
    /// A command that needs text has none.
    NeedsText(SlashCommand),
    /// The client did not take it.
    Rejected(SendRejected),
    /// The client did not take a message without text: a sticker, a GIF or
    /// files.
    NoText,
    /// Slow mode still held back a sticker or a GIF, which is not kept.
    Slow,
}

/// The ring of one message box.
pub struct ComposerRing {
    models: Entity<ViewModels>,
    /// Whose slow mode counts: a channel of the tree, so never a DM's or a
    /// thread's.
    channel: Option<(SessionId, ChannelId)>,
    /// Characters left for the text in the box.
    room: i64,
    /// Why the text in the box did not go; the line over the box says so
    /// until the text changes or the line is closed.
    refused: Option<Refusal>,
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

fn room_left(n: i64) -> Text {
    if n == 1 {
        Text::new(Key::ComposerRoomOne)
    } else {
        Text::new(Key::ComposerRoom).arg("count", n.to_string())
    }
}

/// How long slow mode makes everybody wait, in the words the channel's own
/// settings use.
fn slow_hint(every: Duration) -> Text {
    let seconds = u32::try_from(every.as_secs()).unwrap_or(u32::MAX);
    Text::new(Key::ComposerSlowMode).arg("time", slow_label(seconds).resolve())
}

impl ComposerRing {
    pub(crate) fn new(models: Entity<ViewModels>, cx: &mut Context<Self>) -> Self {
        let m = models.read(cx);
        let (activity, tree) = (m.activity.clone(), m.shown_tree().clone());
        let subs = vec![
            cx.observe(&activity, |this, _, cx| this.moved(cx)),
            cx.observe(&tree, |this, _, cx| this.moved(cx)),
        ];
        Self {
            models,
            channel: None,
            room: limit(),
            refused: None,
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
        self.refused = None;
        cx.notify();
    }

    /// The box holds `text`, as it would be sent. Returns whether the line
    /// over the box ([`Self::bar`]) changed.
    pub(crate) fn typed(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let next = room(text);
        let was = self.refused;
        // Any edit answers a refusal; one for its length stays while the
        // text is too long.
        self.refused = was.filter(|r| *r == Refusal::TooLong && next < 0);
        if next == self.room {
            return self.refused != was;
        }
        self.room = next;
        cx.notify();
        was.is_some()
    }

    /// The view emptied the box, which it does not report as a change.
    pub(crate) fn cleared(&mut self, cx: &mut Context<Self>) {
        self.typed("", cx);
    }

    /// Whether `text` may go now. One that is too long gets the line over
    /// the box.
    pub(crate) fn may_send(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        self.typed(text, cx);
        self.refused = (self.room < 0).then_some(Refusal::TooLong);
        self.refused.is_none() && self.slow(Instant::now(), cx).is_none()
    }

    /// The client did not take a message, with a text that stays in the box
    /// or without one: the line over the box says why.
    pub(crate) fn refuse(&mut self, why: SendRejected, has_text: bool, cx: &mut Context<Self>) {
        self.refused = Some(match why {
            SendRejected::Refused if !has_text => Refusal::NoText,
            why => Refusal::Rejected(why),
        });
        cx.notify();
    }

    /// Slow mode held back a sticker or a GIF: the line over the box counts
    /// down until the next one may go.
    pub(crate) fn hold_back(&mut self, cx: &mut Context<Self>) {
        self.refused = Some(Refusal::Slow);
        cx.notify();
    }

    /// Whether the line over the box counts down.
    pub(crate) fn counts_down(&self) -> bool {
        self.refused == Some(Refusal::Slow)
    }

    /// A command was sent without the text it needs.
    pub(crate) fn needs_text(&mut self, command: SlashCommand, cx: &mut Context<Self>) {
        self.refused = Some(Refusal::NeedsText(command));
        cx.notify();
    }

    /// How long slow mode still holds the viewer back, of how long.
    fn slow(&self, now: Instant, cx: &App) -> Option<(Duration, Duration)> {
        let (session, channel) = self.channel?;
        let m = self.models.read(cx);
        let tree = m.shown_tree().read(cx);
        if tree.session() != Some(session) {
            return None;
        }
        let every = tree.channel(channel)?.slow_mode()?;
        let since = m.activity.read(cx).slow_since(session, channel)?;
        let left = every.checked_sub(now.saturating_duration_since(since))?;
        (!left.is_zero()).then_some((left, every))
    }

    /// Whether slow mode holds the viewer back now.
    pub(super) fn is_slow(&self, cx: &App) -> bool {
        self.slow(Instant::now(), cx).is_some()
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

    /// Whether the line over the box says the text is too long.
    pub(crate) fn is_too_long(&self) -> bool {
        self.refused == Some(Refusal::TooLong)
    }

    /// Why nothing went out: the name of the line over the box, its icon and
    /// its text.
    fn refusal(&self, cx: &App) -> Option<(&'static str, IconName, Text)> {
        Some(match self.refused? {
            Refusal::TooLong => (
                "composer-too-long",
                IconName::FileText,
                too_long(-self.room),
            ),
            Refusal::NeedsText(command) => (
                "composer-refused",
                IconName::CircleAlert,
                Text::new(Key::SlashNeedsText).arg("name", command.name()),
            ),
            Refusal::Rejected(SendRejected::Busy) => (
                "composer-refused",
                IconName::CircleAlert,
                Text::new(Key::ComposerBusy),
            ),
            Refusal::Rejected(SendRejected::NoSession) => (
                "composer-refused",
                IconName::CircleAlert,
                Text::new(Key::ComposerNoSession),
            ),
            Refusal::Rejected(SendRejected::Full) => (
                "composer-refused",
                IconName::CircleAlert,
                Text::new(Key::ComposerOutboxFull),
            ),
            Refusal::Rejected(SendRejected::Refused) => (
                "composer-refused",
                IconName::CircleAlert,
                Text::new(Key::ComposerNotSent),
            ),
            Refusal::NoText => (
                "composer-refused",
                IconName::CircleAlert,
                Text::new(Key::ComposerNotSentNoText),
            ),
            Refusal::Slow => {
                let now = Instant::now();
                let (left, _) = self.slow(now, cx)?;
                (
                    "composer-refused",
                    IconName::CircleAlert,
                    Text::new(Key::ComposerSlowModeWait)
                        .arg("seconds", seconds_left(now + left, now).to_string()),
                )
            }
        })
    }

    /// What the line over the box says (tests).
    pub fn refusal_text(&self, cx: &App) -> Option<String> {
        self.refusal(cx)
            .map(|(_, _, text)| text.resolve().to_string())
    }

    /// The line over the box after Enter on a text that did not go, or a pick
    /// that did not. `as_file` stands on it when the text is too long.
    pub(crate) fn bar(
        &self,
        me: &Entity<Self>,
        as_file: Option<AnyElement>,
        cx: &App,
    ) -> Option<AnyElement> {
        let (name, sign, text) = self.refusal(cx)?;
        let me = me.clone();
        let t = *Theme::of(cx);
        let c = t.colors;
        Some(
            div()
                .debug_selector(move || name.into())
                .flex()
                .items_center()
                .gap(t.space.s2)
                .min_h(px(36.))
                .px(t.space.s3)
                .py(t.space.s1)
                .rounded_t(t.radius.lg)
                .border_1()
                .border_b_0()
                .border_color(c.red.opacity(0.4))
                .bg(c.red.opacity(0.16))
                .text_size(t.text.sm)
                .text_color(c.text_normal)
                .child(icon(sign).flex_none().text_color(c.text_danger))
                // Wraps: the end of the line says what to do.
                .child(div().flex_1().min_w_0().child(text.resolve()))
                .children(as_file.filter(|_| self.is_too_long()))
                .child(
                    div()
                        .debug_selector(|| "composer-refusal-close".into())
                        .child(
                            owncord_ui::kit::Button::icon(
                                "composer-refusal-close",
                                IconName::X,
                                Text::new(Key::Close),
                            )
                            .on_click(move |_, cx| {
                                me.update(cx, |ring, cx| {
                                    ring.refused = None;
                                    cx.notify();
                                });
                            }),
                        ),
                )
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
        if self.counts_down() && self.slow(now, cx).is_none() {
            self.refused = None;
        }
        self.tick = None;
        let (fill, label, tone, hint) = match shown {
            None => return div().into_any_element(),
            Some(Shown::Slow { left, every }) => {
                self.schedule_tick(left, cx);
                (
                    left.as_secs_f32() / every.as_secs_f32(),
                    wait_label(seconds_left(now + left, now)),
                    RingTone::Accent,
                    slow_hint(every),
                )
            }
            Some(Shown::Room(n)) if n < 0 => (1., count_label(n), RingTone::Danger, too_long(-n)),
            Some(Shown::Room(n)) => (
                1. - n as f32 / MAX_MESSAGE_CHARS as f32,
                count_label(n),
                RingTone::Accent,
                room_left(n),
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

    /// The hints beside the ring: a long wait is not told in seconds, and one
    /// is one.
    #[test]
    fn the_hints_read_as_words() {
        let every = |s| slow_hint(Duration::from_secs(s)).resolve().to_string();
        assert_eq!(every(21_600), "Slow mode is on: 6 hours between messages.");
        assert_eq!(every(1), "Slow mode is on: 1 second between messages.");
        assert_eq!(room_left(1).resolve(), "1 character left");
        assert_eq!(room_left(2).resolve(), "2 characters left");
    }

    #[test]
    fn characters_are_counted_and_not_bytes() {
        assert_eq!(room(&"\u{e9}".repeat(3990)), 10);
        assert_eq!(room(&"a".repeat(4318)), -318);
    }
}
