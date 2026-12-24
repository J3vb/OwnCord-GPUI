//! The voice panel (UI-11, layout D): above the user bar while a call is
//! held or joining. Row 1 the connection state and the call timer, row 2
//! the channel name, the Secured chip and the ping, row 3 camera, screen
//! share, music and leave. Below 900 px, where the sidebar is hidden, the
//! call is a strip in the bottom bar instead (UI-10). Each is its own view,
//! so the once-a-second timer redraws it and what holds it, not the other
//! cached parts (G-781).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    Anchor, AnyElement, AnyView, App, AppContext as _, Bounds, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, anchored, canvas,
    deferred, div, point, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{CameraState, ScreenShareState, SoundShareState};
use owncord_ui::kit::{IconName, icon, tooltip};
pub use owncord_ui::voice::{PhaseTone, phase_text, tone_color};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::{CallQuality, PanelPhase, ViewModels, VoicePanel, format_call_timer};

use super::connection_card::ConnectionCard;
use super::ping::quality_look;
use crate::ChatActions;

/// What the panel shows apart from the timer, to redraw only on change.
type Shown = Option<(
    VoicePanel,
    Option<Arc<str>>,
    (CameraState, ScreenShareState, SoundShareState),
    (bool, Option<CallQuality>),
)>;

/// The buttons and the bar of calls with video, from the feature that draws
/// them.
#[derive(Clone)]
pub(crate) struct CallButtons {
    /// The camera button.
    pub(crate) camera: super::call::Press,
    /// Its arrow.
    pub(crate) arrow: super::call::Piece,
    /// The share button; without a handler it is not there.
    pub(crate) screen: Option<super::call::Press>,
    /// The music button.
    pub(crate) music: super::call::Press,
    /// Whose music the user listens to.
    pub(crate) listening: AnyView,
}

/// How the held call is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallLook {
    /// The sidebar's three rows (UI-11).
    Panel,
    /// The narrow layout's one line in the bottom bar (UI-10): state dot,
    /// channel, lock, timer, leave.
    Strip,
}

/// The panel view.
pub struct VoicePanelView {
    look: CallLook,
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    tick: Option<Task<()>>,
    shown: Shown,
    /// The connection card (UI-66), while it is open.
    card: Option<Entity<ConnectionCard>>,
    /// Where the ping was painted: a press on it is not one outside the card.
    ping_at: Rc<Cell<Bounds<Pixels>>>,
    /// `None` without calls with video.
    calls: Option<CallButtons>,
    _subscriptions: Vec<Subscription>,
}

fn shown(models: &Entity<ViewModels>, cx: &App) -> Shown {
    let call = models.read(cx).voice.read(cx);
    call.panel(Instant::now()).map(|p| {
        (
            VoicePanel {
                elapsed: Duration::ZERO,
                ..p
            },
            call.channel_name(),
            (call.camera(), call.screen(), call.music()),
            (call.held(), call.ping().map(|p| p.quality)),
        )
    })
}

impl VoicePanelView {
    /// The call of `models` drawn as `look`; leave goes to `chat`.
    pub fn new(
        look: CallLook,
        models: Entity<ViewModels>,
        chat: Rc<dyn ChatActions>,
        cx: &mut Context<Self>,
    ) -> Self {
        let voice = models.read(cx).voice.clone();
        // The call status changes with every speaking report; the panel
        // redraws only when what it shows changes (the timer ticks itself).
        let subs = vec![cx.observe(&voice, |this: &mut Self, _, cx| {
            let now = shown(&this.models, cx);
            if now != this.shown {
                if now.is_none() {
                    this.card = None;
                }
                this.shown = now;
                cx.notify();
            }
        })];
        let shown = shown(&models, cx);
        Self {
            look,
            models,
            chat,
            tick: None,
            shown,
            card: None,
            ping_at: Rc::default(),
            calls: None,
            _subscriptions: subs,
        }
    }

    /// Opens the connection card, or closes it.
    fn toggle_card(&mut self, cx: &mut Context<Self>) {
        if !self.close_card(cx) {
            let models = self.models.clone();
            self.card = Some(cx.new(|cx| ConnectionCard::new(models, cx)));
            cx.notify();
        }
    }

    /// Closes the connection card; false when it is not open.
    pub(crate) fn close_card(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.card.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    /// The ping of the call, which opens the connection card.
    fn ping(&self, ms: u32, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let ping = self.models.read(cx).voice.read(cx).ping();
        let color = ping.map_or(t.colors.green, |p| quality_look(p.quality, cx).0);
        let (at, hover) = (Rc::clone(&self.ping_at), t.colors.bg_hover);
        owncord_ui::pressable(div().id("voice-ping"), cx)
            .debug_selector(|| "voice-ping".into())
            .relative()
            .flex_none()
            .px(px(4.))
            .mr(px(-4.))
            .rounded(t.radius.sm)
            .text_size(t.text.sm)
            .text_color(color)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_card(cx)))
            .when(self.card.is_none(), |d| {
                d.tooltip(tooltip(Text::new(Key::LinkOpen).resolve()))
            })
            .child(
                Text::new(Key::VoicePing)
                    .arg("ms", ms.to_string())
                    .resolve(),
            )
            .child(
                canvas(move |b, _, _| at.set(b), |_, (), _, _| {})
                    .absolute()
                    .size_full()
                    .inset_0(),
            )
    }

    /// The card, over the panel's top left corner.
    fn card(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let card = self.card.clone()?;
        let at = Rc::clone(&self.ping_at);
        let me = cx.entity().downgrade();
        let shown = div()
            .on_mouse_down_out(move |ev, _, cx| {
                if !at.get().contains(&ev.position) {
                    drop(me.update(cx, |p, cx| p.close_card(cx)));
                }
            })
            .child(card);
        let anchored = anchored()
            .anchor(Anchor::BottomLeft)
            .offset(point(px(0.), px(-8.)))
            .snap_to_window_with_margin(px(8.))
            .child(shown);
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(deferred(anchored).with_priority(1)),
        )
    }

    /// Shows the buttons of calls with video.
    pub(crate) fn set_call_buttons(&mut self, calls: CallButtons, cx: &mut Context<Self>) {
        self.calls = Some(calls);
        cx.notify();
    }

    /// The panel's content now (tests).
    pub fn panel(&self, cx: &App) -> Option<VoicePanel> {
        self.models.read(cx).voice.read(cx).panel(Instant::now())
    }

    /// Redraws when the timer's second changes.
    fn schedule_tick(&mut self, elapsed: Duration, cx: &mut Context<Self>) {
        let into = Duration::from_nanos(u64::from(elapsed.subsec_nanos()));
        let wait = Duration::from_secs(1).saturating_sub(into);
        self.tick = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |_, cx| cx.notify()).ok();
        }));
    }

    /// The call's channel, from its own session's tree, whichever server
    /// is open.
    fn channel_name(&self, cx: &App) -> SharedString {
        self.models
            .read(cx)
            .voice
            .read(cx)
            .channel_name()
            .map(|n| SharedString::from(n.to_string()))
            .unwrap_or_default()
    }

    /// The strip: what the panel says in words is the dot's colour and the
    /// tooltip.
    fn strip(&self, panel: &VoicePanel, cx: &App) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (key, tone) = phase_text(panel.phase);
        let (chat, session) = (Rc::clone(&self.chat), panel.session);
        div()
            .id("voice-strip")
            .debug_selector(|| "voice-strip".into())
            .h_full()
            .max_w(px(280.))
            .min_w_0()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .pl(px(10.))
            .pr(px(4.))
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .text_size(t.text.sm)
            .child(
                div()
                    .id("voice-strip-state")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .tooltip(tooltip(Text::new(key).resolve()))
                    .child(
                        div()
                            .flex_none()
                            .size(px(8.))
                            .rounded_full()
                            .bg(tone_color(tone, cx)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(self.channel_name(cx)),
                    )
                    .when(panel.secured, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "voice-strip-secured".into())
                                .flex_none()
                                .text_color(c.green)
                                .child(icon(IconName::Lock).size(px(12.))),
                        )
                    }),
            )
            .child(
                div()
                    .debug_selector(|| "voice-strip-timer".into())
                    .flex_none()
                    .text_color(c.text_muted)
                    .child(format_call_timer(panel.elapsed)),
            )
            .child(
                owncord_ui::pressable(div().id("voice-strip-leave"), cx)
                    .debug_selector(|| "voice-strip-leave".into())
                    .flex_none()
                    .size(px(28.))
                    .rounded(t.radius.md)
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(c.danger_fill)
                    .text_color(c.on_fill)
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.danger_fill_hover))
                    .tooltip(tooltip(Text::new(Key::VoiceLeave).resolve()))
                    .on_click(move |_, _, cx| chat.leave_voice(session, cx))
                    .child(icon(IconName::PhoneOff).size(px(15.))),
            )
    }
}

/// The green "Secured" mark of a call whose media is encrypted.
pub(super) fn secured_chip(id: &'static str, cx: &App) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    let c = t.colors;
    div()
        .id(id)
        .debug_selector(move || id.into())
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(6.))
        .h(px(18.))
        .rounded_full()
        .border_1()
        .border_color(c.green.opacity(0.6))
        .text_size(t.text.xs)
        .text_color(c.green)
        .child(icon(IconName::Lock).size(px(11.)))
        .child(Text::new(Key::VoiceSecured).resolve())
        .tooltip(tooltip(Text::new(Key::VoiceSecuredTooltip).resolve()))
}

/// One of row 3's square buttons.
fn panel_button(
    id: &'static str,
    glyph: IconName,
    label: Key,
    leave: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = Theme::of(cx);
    let c = t.colors;
    owncord_ui::pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .flex_1()
        .h(px(32.))
        .rounded(t.radius.md)
        .flex()
        .items_center()
        .justify_center()
        .map(|d| {
            if leave {
                d.bg(c.danger_fill)
                    .text_color(c.on_fill)
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.danger_fill_hover))
                    .tooltip(tooltip(Text::new(label).resolve()))
            } else {
                d.bg(c.bg_input)
                    .border_1()
                    .border_color(c.border)
                    .text_color(c.interactive_normal)
            }
        })
        .child(icon(glyph).size(px(18.)))
}

/// The button that shares a screen or music: lit while that is shared,
/// dimmed until the call is held.
fn share_button(
    (id, glyph, label): (&'static str, IconName, Key),
    (on, held): (bool, bool),
    press: super::call::Press,
    cx: &App,
) -> AnyElement {
    let c = Theme::of(cx).colors;
    panel_button(id, glyph, label, false, cx)
        .when(on, |d| {
            d.border_0()
                .bg(c.accent)
                .text_color(c.on_accent)
                .hover(move |s| s.bg(c.accent).opacity(0.9))
        })
        .map(|d| {
            // One that is on stops also while a lost call is joined again.
            if held || on {
                d.cursor_pointer()
            } else {
                d.opacity(0.4)
            }
        })
        .tooltip(tooltip(Text::new(label).resolve()))
        .on_click(move |_, window, cx| press(window, cx))
        .into_any_element()
}

impl Render for VoicePanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let slot = div()
            .id("voice-panel-slot")
            .debug_selector(|| "voice-panel-slot".into())
            .flex_none();
        let Some(panel) = self.panel(cx) else {
            self.tick = None;
            return slot.into_any_element();
        };
        self.schedule_tick(panel.elapsed, cx);
        if self.look == CallLook::Strip {
            return self.strip(&panel, cx).into_any_element();
        }
        let t = *Theme::of(cx);
        let c = t.colors;
        let (key, tone) = phase_text(panel.phase);
        let tone = tone_color(tone, cx);
        let name = self.channel_name(cx);
        let mut buttons: Vec<AnyElement> = Vec::new();
        if let Some(CallButtons { camera, arrow, .. }) = &self.calls {
            let press = Rc::clone(camera);
            let call = self.models.read(cx).voice.read(cx);
            let (on, held) = (call.camera() != CameraState::Off, call.held());
            let label = if on {
                Key::CallCameraOff
            } else {
                Key::CallCameraOn
            };
            let (fill, ink) = if on {
                (c.accent, c.on_accent)
            } else {
                (c.bg_input, c.interactive_normal)
            };
            let button = panel_button("voice-camera", IconName::Video, Key::VoiceCamera, false, cx)
                .border_0()
                .bg(fill)
                .text_color(ink)
                .when(held, |d| d.cursor_pointer())
                .tooltip(tooltip(Text::new(label).resolve()))
                .on_click(move |_, window, cx| press(window, cx));
            buttons.push(
                div()
                    .flex_1()
                    .min_w(px(52.))
                    .flex()
                    .items_center()
                    .rounded(t.radius.md)
                    .bg(fill)
                    .text_color(ink)
                    .when(!held, |d| d.opacity(0.4))
                    .child(button)
                    .child(div().w(px(1.)).h(px(18.)).bg(ink.opacity(0.3)))
                    .child(arrow())
                    .into_any_element(),
            );
        }
        if let Some(press) = self.calls.as_ref().and_then(|c| c.screen.clone()) {
            let call = self.models.read(cx).voice.read(cx);
            let on = call.screen() != ScreenShareState::Off;
            let label = if on {
                Key::ShareButtonOn
            } else {
                Key::ShareButton
            };
            buttons.push(share_button(
                ("voice-screen", IconName::Monitor, label),
                (on, call.held()),
                press,
                cx,
            ));
        }
        if let Some(press) = self.calls.as_ref().map(|c| Rc::clone(&c.music)) {
            let call = self.models.read(cx).voice.read(cx);
            let on = call.music() != SoundShareState::Off;
            let label = if on { Key::MusicStop } else { Key::MusicShare };
            buttons.push(share_button(
                ("voice-music", IconName::Music, label),
                (on, call.held()),
                press,
                cx,
            ));
        }
        let (chat, session) = (Rc::clone(&self.chat), panel.session);
        buttons.push(
            panel_button("voice-leave", IconName::PhoneOff, Key::VoiceLeave, true, cx)
                .on_click(move |_, _, cx| chat.leave_voice(session, cx))
                .into_any_element(),
        );
        slot.debug_selector(|| "voice-panel".into())
            .mx(t.space.s2)
            .mb(t.space.s2)
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .relative()
            .rounded(t.radius.lg)
            .bg(c.bg_tertiary)
            .border_1()
            .border_color(c.border)
            // The accent edge of layout D's panel.
            .child(
                // G-370: an overlay whose only border is its top one, so
                // the accent follows the rounded corners.
                div()
                    .absolute()
                    .top(px(-1.))
                    .left(px(-1.))
                    .right(px(-1.))
                    .bottom(px(-1.))
                    .rounded(t.radius.lg)
                    .border_t_2()
                    .border_color(c.accent),
            )
            .child(
                div()
                    .debug_selector(|| "voice-status".into())
                    .flex()
                    .items_start()
                    .gap(t.space.s2)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_start()
                            .gap(px(6.))
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::BOLD)
                            .text_color(tone)
                            .when(panel.phase == PanelPhase::Connected, |d| {
                                d.child(div().pt(px(1.)).child(icon(IconName::Wifi).size(px(16.))))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    // A phase stays on one line; only a
                                    // failure line wraps.
                                    .when(!matches!(panel.phase, PanelPhase::Failed(_)), |d| {
                                        d.truncate()
                                    })
                                    .child(Text::new(key).resolve()),
                            ),
                    )
                    .child(
                        div()
                            .debug_selector(|| "voice-timer".into())
                            .flex_none()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(format_call_timer(panel.elapsed)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(t.text.md)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(name),
                    )
                    .when(panel.secured, |d| {
                        d.child(secured_chip("voice-secured", cx))
                    })
                    .child(div().flex_1())
                    .when_some(panel.ping_ms, |d, ms| d.child(self.ping(ms, cx))),
            )
            .children(self.calls.as_ref().map(|c| c.listening.clone()))
            .child(div().flex().gap(t.space.s2).children(buttons))
            .children(self.card(cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use owncord_viewmodel::CallFailure;

    use super::*;

    #[test]
    fn row_one_uses_the_current_client_s_words() {
        let text = |p| Text::new(phase_text(p).0).resolve().to_string();
        assert_eq!(text(PanelPhase::Connected), "Voice connected");
        assert_eq!(text(PanelPhase::Connecting), "Connecting\u{2026}");
        assert_eq!(text(PanelPhase::Reconnecting), "Reconnecting\u{2026}");
        assert_eq!(
            text(PanelPhase::Failed(CallFailure::JoinFailed)),
            "Failed to join voice \u{2014} connection error"
        );
        assert_eq!(phase_text(PanelPhase::Connected).1, PhaseTone::Good);
        assert_eq!(phase_text(PanelPhase::Connecting).1, PhaseTone::Neutral);
        assert_eq!(
            phase_text(PanelPhase::Failed(CallFailure::Lost)).1,
            PhaseTone::Bad
        );
    }
}
