//! The offline banner (UI-07): under the channel header's top edge while a
//! connection that was up is being won back, with the retry countdown and
//! Retry now, and before a restart the server announced. Its own view: the once-a-second countdown leaves
//! the cached parts alone (G-781).

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window,
    div, prelude::FluentBuilder as _,
};
use owncord_client::types::SessionId;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::{Lost, ViewModels};

use crate::ChatActions;

/// What the banner says, and whether it offers Retry now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BannerText {
    /// The line.
    pub text: SharedString,
    /// Retry now is offered.
    pub retry_now: bool,
}

/// Whole seconds left until `at`, rounded up, as the countdown shows them.
pub fn seconds_left(at: Instant, now: Instant) -> u64 {
    let left = at.saturating_duration_since(now);
    left.as_secs() + u64::from(left.subsec_nanos() > 0)
}

/// The banner for `lost` at `now`.
pub fn banner_text(lost: Lost, now: Instant) -> BannerText {
    match lost {
        Lost::Waiting { at, can_retry_now } => {
            let secs = seconds_left(at, now);
            let key = if can_retry_now {
                Key::OfflineRetryIn
            } else {
                Key::OfflineRestart
            };
            BannerText {
                text: if secs == 0 {
                    Text::new(Key::OfflineReconnecting).resolve()
                } else {
                    Text::new(key).arg("seconds", secs.to_string()).resolve()
                },
                retry_now: can_retry_now && secs > 0,
            }
        }
        Lost::Restarting { at } => {
            let secs = seconds_left(at, now);
            BannerText {
                text: if secs == 0 {
                    Text::new(Key::RestartNow).resolve()
                } else {
                    Text::new(Key::RestartIn)
                        .arg("seconds", secs.to_string())
                        .resolve()
                },
                retry_now: false,
            }
        }
        Lost::Dialling => BannerText {
            text: Text::new(Key::OfflineReconnecting).resolve(),
            retry_now: false,
        },
        Lost::Unreadable { at } => {
            let secs = seconds_left(at, now);
            BannerText {
                text: Text::new(Key::OfflineUnreadable)
                    .arg("seconds", secs.to_string())
                    .resolve(),
                retry_now: secs > 0,
            }
        }
        Lost::Busy => BannerText {
            text: Text::new(Key::OfflineBusy).resolve(),
            retry_now: false,
        },
    }
}

/// The lost state of the session the main pane shows.
pub fn shown_lost(models: &Entity<ViewModels>, cx: &App) -> Option<(SessionId, Lost)> {
    let m = models.read(cx);
    let session = m.navigator.read(cx).session()?;
    let lost = m
        .servers
        .read(cx)
        .entries()
        .iter()
        .find(|e| e.session == Some(session))?
        .lost?;
    Some((session, lost))
}

/// Whether nothing reaches the server of the main pane.
pub fn is_offline(models: &Entity<ViewModels>, cx: &App) -> bool {
    shown_lost(models, cx).is_some_and(|(_, lost)| lost.is_offline())
}

/// The banner view.
pub struct OfflineBanner {
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    tick: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl OfflineBanner {
    /// The banner over `models`; Retry now goes to `chat`.
    pub fn new(
        models: Entity<ViewModels>,
        chat: Rc<dyn ChatActions>,
        cx: &mut Context<Self>,
    ) -> Self {
        let m = models.read(cx);
        let (servers, navigator) = (m.servers.clone(), m.navigator.clone());
        let subs = vec![
            cx.observe(&servers, |_, _, cx| cx.notify()),
            cx.observe(&navigator, |_, _, cx| cx.notify()),
        ];
        Self {
            models,
            chat,
            tick: None,
            _subscriptions: subs,
        }
    }

    /// Redraws when the shown second changes; nothing ticks otherwise.
    fn schedule_tick(&mut self, at: Instant, now: Instant, cx: &mut Context<Self>) {
        let left = at.saturating_duration_since(now);
        if left.is_zero() {
            self.tick = None;
            return;
        }
        let into_second = Duration::from_nanos(u64::from(left.subsec_nanos()));
        let wait = if into_second.is_zero() {
            Duration::from_secs(1)
        } else {
            into_second
        };
        self.tick = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |_, cx| cx.notify()).ok();
        }));
    }
}

impl Render for OfflineBanner {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((session, lost)) = shown_lost(&self.models, cx) else {
            self.tick = None;
            return div().into_any_element();
        };
        let now = Instant::now();
        match lost {
            Lost::Waiting { at, .. } | Lost::Unreadable { at } | Lost::Restarting { at } => {
                self.schedule_tick(at, now, cx);
            }
            Lost::Dialling | Lost::Busy => self.tick = None,
        }
        let banner = banner_text(lost, now);
        let t = *Theme::of(cx);
        let c = t.colors;
        let chat = Rc::clone(&self.chat);
        div()
            .debug_selector(|| "offline-banner".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .px(t.space.s4)
            .py(t.space.s2)
            .bg(c.yellow.opacity(0.14))
            .border_b_1()
            .border_color(c.yellow.opacity(0.5))
            .text_size(t.text.md)
            .child(
                div()
                    .flex_none()
                    .text_color(c.yellow)
                    .child(icon(IconName::WifiOff)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(c.text_normal)
                    .child(banner.text),
            )
            .when(banner.retry_now, |d| {
                d.child(
                    owncord_ui::pressable(div().id("offline-retry-now"), cx)
                        .debug_selector(|| "offline-retry-now".into())
                        .flex_none()
                        .cursor_pointer()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c.text_link)
                        .underline()
                        .child(Text::new(Key::OfflineRetryNow).resolve())
                        .on_click(move |_, _, cx| chat.retry_now(session, cx)),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_countdown_rounds_up_and_ends_in_reconnecting() {
        let now = Instant::now();
        let lost = |ms, can_retry_now| Lost::Waiting {
            at: now + Duration::from_millis(ms),
            can_retry_now,
        };
        assert_eq!(seconds_left(now + Duration::from_millis(3_200), now), 4);
        assert_eq!(seconds_left(now + Duration::from_secs(4), now), 4);
        assert_eq!(seconds_left(now, now + Duration::from_secs(1)), 0);
        let b = banner_text(lost(3_200, true), now);
        assert_eq!(b.text.as_ref(), "Connection lost. Retrying in 4 s");
        assert!(b.retry_now);
        let b = banner_text(lost(3_200, false), now);
        assert_eq!(b.text.as_ref(), "The server is restarting. Retrying in 4 s");
        assert!(!b.retry_now, "a restart wait cannot be cut short");
        let b = banner_text(lost(0, true), now);
        assert_eq!(b.text.as_ref(), "Connection lost. Reconnecting…");
        assert!(!b.retry_now);
    }

    #[test]
    fn an_announced_restart_counts_down_while_still_connected() {
        let now = Instant::now();
        let at = now + Duration::from_secs(5);
        let b = banner_text(Lost::Restarting { at }, now);
        assert_eq!(b.text.as_ref(), "Server restarting in 5 seconds…");
        assert!(!b.retry_now);
        let b = banner_text(Lost::Restarting { at }, at);
        assert_eq!(b.text.as_ref(), "Server restarting…");
    }

    #[test]
    fn a_server_that_cannot_be_read_is_named_with_a_way_to_retry() {
        let now = Instant::now();
        let at = now + Duration::from_secs(8);
        let b = banner_text(Lost::Unreadable { at }, now);
        assert!(
            b.text.contains("cannot read") && b.text.contains("8 s"),
            "{}",
            b.text
        );
        assert!(b.retry_now);
        assert!(!banner_text(Lost::Unreadable { at: now }, now).retry_now);
    }
}
