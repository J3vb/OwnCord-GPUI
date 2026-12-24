//! The top bar's ping during a call (UI-58): four signal bars and the round
//! trip, left of the connection state. Its own view: a measurement every
//! two seconds leaves the cached parts that do not hold it alone (G-781).
//!
//! The rules and the bars follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/deck/deckPing.ts` and `Client/src/lib/icons.ts`
//! (`createSignalIcon`).

use gpui::{
    App, Context, Entity, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_ui::kit::tooltip;
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::{CallPing, CallQuality, ViewModels};

use super::shell::{Fold, ServerShell};

/// The colour of `quality` and its word.
pub(super) fn quality_look(quality: CallQuality, cx: &App) -> (Hsla, Key) {
    let c = Theme::of(cx).colors;
    match quality {
        CallQuality::Good => (c.text_positive, Key::QualityGood),
        CallQuality::Fair => (c.text_warning, Key::QualityFair),
        CallQuality::Poor => (c.text_danger, Key::QualityPoor),
        CallQuality::Bad => (c.text_danger, Key::QualityBad),
    }
}

/// The ping view.
pub struct PingView {
    models: Entity<ViewModels>,
    shown: Option<CallPing>,
    _voice: Subscription,
}

fn current(models: &Entity<ViewModels>, cx: &App) -> Option<CallPing> {
    models.read(cx).voice.read(cx).ping()
}

impl PingView {
    /// The ping of the call in `models`.
    pub fn new(models: Entity<ViewModels>, cx: &mut Context<Self>) -> Self {
        let voice = models.read(cx).voice.clone();
        let watch = cx.observe(&voice, |this: &mut Self, _, cx| {
            let now = current(&this.models, cx);
            if now != this.shown {
                this.shown = now;
                cx.notify();
            }
        });
        Self {
            shown: current(&models, cx),
            models,
            _voice: watch,
        }
    }
}

impl Render for PingView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(ping) = self.shown else {
            return div().id("call-ping");
        };
        let t = *Theme::of(cx);
        let c = t.colors;
        let lit = match ping.quality {
            CallQuality::Good => 4,
            CallQuality::Fair => 3,
            CallQuality::Poor => 2,
            CallQuality::Bad => 1,
        };
        let (color, word) = quality_look(ping.quality, cx);
        let ms = ping.ms.to_string();
        let bars = (0..4_u8).map(|n| {
            div()
                .w(px(3.))
                .h(px(f32::from(n + 1) * 3.))
                .rounded(px(0.5))
                .bg(if n < lit { color } else { c.border_control })
        });
        div()
            .id("call-ping")
            .debug_selector(|| "call-ping".into())
            .flex_none()
            .pl(px(12.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(t.text.sm)
            .text_color(c.text_normal)
            .tooltip(tooltip(
                Text::new(Key::CallPingQuality)
                    .arg("ms", ms.clone())
                    .arg("quality", Text::new(word).resolve().to_string())
                    .resolve(),
            ))
            .child(
                div()
                    .h(px(12.))
                    .flex()
                    .items_end()
                    .gap(px(2.))
                    .children(bars),
            )
            // The narrow top bar has room for the bars alone.
            .when(ServerShell::fold(window) != Fold::Narrow, |d| {
                d.child(Text::new(Key::VoicePing).arg("ms", ms).resolve())
            })
    }
}
