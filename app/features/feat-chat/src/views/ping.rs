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

/// Four signal bars in a square of `size`: as many lit as `quality` is good,
/// none without one.
pub(super) fn signal_bars(quality: Option<CallQuality>, size: f32, cx: &App) -> gpui::Div {
    let lit = match quality {
        Some(CallQuality::Good) => 4,
        Some(CallQuality::Fair) => 3,
        Some(CallQuality::Poor) => 2,
        Some(CallQuality::Bad) => 1,
        None => 0,
    };
    let dim = Theme::of(cx).colors.bg_active;
    let ink = quality.map_or(dim, |q| quality_look(q, cx).0);
    // The picture is 22 wide and 16 high.
    let unit = size / 22.;
    div()
        .flex_none()
        .relative()
        .size(px(size))
        .children((0..4_u8).map(|n| {
            let n = (n, f32::from(n));
            div()
                .absolute()
                .left(px((2. + n.1 * 5.) * unit))
                .bottom(px((size - 16. * unit) / 2.))
                .w(px(3. * unit))
                .h(px((n.1 + 1.) * 4. * unit))
                .rounded(px(0.5))
                .bg(if n.0 < lit { ink } else { dim })
        }))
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
        let word = quality_look(ping.quality, cx).1;
        let ms = ping.ms.to_string();
        div()
            .id("call-ping")
            .debug_selector(|| "call-ping".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .tooltip(tooltip(
                Text::new(Key::CallPingQuality)
                    .arg("ms", ms.clone())
                    .arg("quality", Text::new(word).resolve().to_string())
                    .resolve(),
            ))
            .child(signal_bars(Some(ping.quality), 16., cx))
            // The narrow top bar has room for the bars alone.
            .when(ServerShell::fold(window, cx) != Fold::Narrow, |d| {
                d.child(Text::new(Key::VoicePing).arg("ms", ms).resolve())
            })
    }
}
