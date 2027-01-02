//! The voice panel (UI-11): above the user bar while a call is
//! held or joining. Row 1 the connection state and the call timer, row 2
//! the channel name, the Secured chip, the ping and the noise button, row 3
//! camera, screen share, music and leave. Below 900 px, where the sidebar is
//! hidden, the call is a strip in the bottom bar instead (UI-10). Each is its
//! own view, so the once-a-second timer redraws it and what holds it, not the
//! other cached parts (G-781).
//!
//! The panel is that of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/VoiceWidget.ts` and
//! `Client/src/styles/app/voice-widget.css`.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyView, App, AppContext as _, Bounds, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, SharedString, Styled as _, Subscription, Task,
    Window, div, prelude::FluentBuilder as _, px, relative,
};
use owncord_client::types::{CameraState, ScreenShareState, SoundShareState};
use owncord_ui::voice::call_name;
pub use owncord_ui::voice::{
    PhaseTone, extra_text, phase_line, phase_text, secured_text, tone_color,
};
use owncord_ui::{CardButton, Key, Text, Theme};
use owncord_viewmodel::{
    CallExtra, CallQuality, OwnMic, PanelPhase, ViewModels, VoicePanel, WhyOff, format_call_timer,
    now_unix_ms,
};

use super::call_server::CallServer;
use super::connection_card::ConnectionCard;
use super::shell::ServerShell;
use super::voice_rooms::each_second;
use crate::ChatActions;

mod call_bar;
mod chip;
mod controls;
mod grant_mic;
mod link;
mod phone;
mod signal;
mod strip;

pub(super) use call_bar::CallBar;
pub(super) use chip::secured_chip;

/// What the panel shows apart from the timer, to redraw only on change.
type Shown = Option<(
    VoicePanel,
    Option<Arc<str>>,
    (CameraState, ScreenShareState, SoundShareState),
    [Option<WhyOff>; 3],
    Option<(Option<CallQuality>, Option<u32>)>,
    Option<CallServer>,
    bool,
)>;

/// The buttons and the bar of calls with video, from the feature that draws
/// them.
#[derive(Clone)]
pub(crate) struct CallButtons {
    /// The camera button.
    pub(crate) camera: super::call::Press,
    /// The share button; without a handler it is not there.
    pub(crate) screen: Option<super::call::Press>,
    /// The share button, for the card above it.
    pub(crate) share_button: Entity<CardButton>,
    /// The music button.
    pub(crate) music: super::call::Press,
    /// Whose music the user listens to.
    pub(crate) listening: AnyView,
    /// Switches strong noise suppression.
    pub(crate) noise: AnyView,
}

/// How the held call is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallLook {
    /// The sidebar's three rows (UI-11).
    Panel,
    /// The narrow layout's one line in the bottom bar (UI-10): state dot,
    /// channel, lock, timer, what the user shares, leave. A phone has a row
    /// over the full width instead (UI-270).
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
    /// The panel's left edge in the window.
    panel_left: Rc<Cell<Pixels>>,
    /// What came of asking for the microphone.
    grant: grant_mic::Grant,
    /// `None` without calls with video.
    calls: Option<CallButtons>,
    _share: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

fn shown(models: &Entity<ViewModels>, cx: &App) -> Shown {
    let m = models.read(cx);
    let call = m.voice.read(cx);
    call.panel(Instant::now()).map(|p| {
        let server = CallServer::of(m, p.session, cx);
        (
            VoicePanel {
                elapsed: Duration::ZERO,
                ..p
            },
            call.channel_name(),
            (call.camera(), call.screen(), call.music()),
            CallExtra::ALL.map(|what| call.why_off(what)),
            call.link().map(|l| (l.quality, l.ping_ms)),
            server,
            call.own_mic() == OwnMic::NoMicrophone,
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
        let m = models.read(cx);
        let (voice, servers) = (m.voice.clone(), m.servers.clone());
        // The call status changes with every speaking report; the panel
        // redraws only when what it shows changes (the timer ticks itself).
        let subs = vec![
            cx.observe(&voice, |this, _, cx| this.follow(cx)),
            cx.observe(&servers, |this, _, cx| this.follow(cx)),
        ];
        let shown = shown(&models, cx);
        Self {
            look,
            models,
            chat,
            tick: None,
            shown,
            card: None,
            ping_at: Rc::default(),
            panel_left: Rc::default(),
            grant: grant_mic::Grant::default(),
            calls: None,
            _share: None,
            _subscriptions: subs,
        }
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let now = shown(&self.models, cx);
        if now != self.shown {
            if now.is_none() {
                self.card = None;
            }
            if !now.as_ref().is_some_and(|s| s.6) {
                self.grant = grant_mic::Grant::default();
            }
            self.shown = now;
            cx.notify();
        }
    }

    /// The call's server, once there are more.
    fn server(&self, cx: &App) -> Option<CallServer> {
        let call = self.panel(cx)?;
        CallServer::of(self.models.read(cx), call.session, cx)
    }

    /// Opens the connection card, or closes it.
    fn toggle_card(&mut self, cx: &mut Context<Self>) {
        if !self.close_card(cx) {
            let (models, at) = (self.models.clone(), Rc::clone(&self.ping_at));
            self.card = Some(cx.new(|cx| ConnectionCard::new(models, at, cx)));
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

    /// Shows the buttons of calls with video.
    pub(crate) fn set_call_buttons(&mut self, calls: CallButtons, cx: &mut Context<Self>) {
        self._share = Some(cx.observe(&calls.share_button, |_, _, cx| cx.notify()));
        self.calls = Some(calls);
        cx.notify();
    }

    /// The panel's content now (tests).
    pub fn panel(&self, cx: &App) -> Option<VoicePanel> {
        self.models.read(cx).voice.read(cx).panel(Instant::now())
    }

    fn call_name(&self, cx: &App) -> SharedString {
        call_name(self.models.read(cx).voice.read(cx))
    }
}

impl Render for VoicePanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let slot = div()
            .id("voice-panel-slot")
            .debug_selector(|| "voice-panel-slot".into())
            .flex_none();
        let Some(mut panel) = self.panel(cx) else {
            self.tick = None;
            return slot.into_any_element();
        };
        let now = now_unix_ms();
        self.tick = Some(each_second::next(now, cx));
        panel.elapsed = each_second::on_the_second(panel.elapsed, now);
        if self.look == CallLook::Strip {
            if ServerShell::on_phone(window, cx) {
                return self.phone_row(&panel, cx).into_any_element();
            }
            return self.strip(&panel, cx).into_any_element();
        }
        let t = *Theme::of(cx);
        let c = t.colors;
        let (state, tone) = phase_line(panel.phase, panel.session, self.models.read(cx), cx);
        let state = match panel.phase {
            PanelPhase::Reconnecting => Text::new(Key::VoicePanelReconnecting).resolve(),
            _ => state,
        };
        let tone = tone_color(tone, cx);
        let name = self.call_name(cx);
        // A failure and a phase with a name wrap; the others stay on one line.
        let wraps = matches!(panel.phase, PanelPhase::Failed(_) | PanelPhase::Waiting(_));
        let status = div()
            .flex()
            .gap(px(6.))
            .map(|d| {
                if wraps {
                    d.items_start()
                } else {
                    d.items_center()
                }
            })
            .child(
                div()
                    .debug_selector(|| "voice-status".into())
                    .flex_1()
                    .min_w_0()
                    .when(!wraps, |d| d.truncate())
                    .text_size(t.text.sm)
                    .line_height(relative(1.23))
                    .font_weight(FontWeight::BOLD)
                    .text_color(tone)
                    .child(state),
            )
            .child(
                div()
                    .debug_selector(|| "voice-timer".into())
                    .flex_none()
                    .child(format_call_timer(panel.elapsed)),
            );
        let place = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(self.call_link(name, cx))
            .when(panel.secured, |d| {
                d.child(secured_chip("voice-secured", panel.not_decrypted, cx))
            })
            .child(div().ml_auto().flex_none().child(self.signal(cx)))
            .children(self.calls.as_ref().map(|c| c.noise.clone()));
        slot.debug_selector(|| "voice-panel".into())
            .relative()
            .p(px(8.))
            .border_t_1()
            .border_color(c.border)
            .child(self.note_left())
            .children(self.calls.as_ref().map(|c| c.listening.clone()))
            .child(
                div()
                    .pt(px(2.))
                    .px(px(4.))
                    .pb(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .text_size(t.text.xs)
                    .line_height(relative(1.25))
                    .text_color(c.text_muted)
                    .child(status)
                    .child(place)
                    .children(self.server(cx)),
            )
            .children(self.grant_mic(cx))
            .child(self.controls(panel.session, cx))
            .children(self.card(window, cx))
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
        assert_eq!(text(PanelPhase::Connected), "Voice Connected");
        assert_eq!(text(PanelPhase::Connecting), "Connecting\u{2026}");
        assert_eq!(text(PanelPhase::Reconnecting), "Reconnecting\u{2026}");
        assert_eq!(
            text(PanelPhase::Failed(CallFailure::JoinFailed)),
            "Failed to join voice — connection error"
        );
        assert_eq!(phase_text(PanelPhase::Connected).1, PhaseTone::Good);
        assert_eq!(phase_text(PanelPhase::Connecting).1, PhaseTone::Neutral);
        assert_eq!(
            phase_text(PanelPhase::Failed(CallFailure::Lost)).1,
            PhaseTone::Bad
        );
    }
}
