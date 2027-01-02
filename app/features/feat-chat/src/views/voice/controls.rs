//! The voice panel's row of buttons (UI-11): camera, screen, music and leave.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/features/voice/VoiceWidget.ts`
//! (`buildControls`) and `Client/src/styles/app/voice-widget.css`
//! (`.vw-controls`).

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, Stateful,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::types::{CameraState, ScreenShareState, SessionId, SoundShareState};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::voice::extra_text;
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::CallExtra;

use super::VoicePanelView;
use crate::views::call::Press;

fn button(id: &'static str, glyph: IconName, label: Key, cx: &App) -> Stateful<gpui::Div> {
    let t = Theme::of(cx);
    owncord_ui::pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .flex_1()
        .h(t.layout.row(px(32.)))
        .rounded(t.radius.sm)
        .flex()
        .items_center()
        .justify_center()
        .tooltip(tooltip(Text::new(label).resolve()))
        .child(icon(glyph).size(px(18.)))
}

impl VoicePanelView {
    /// The button that starts and stops `what`: red while it runs, dimmed
    /// while it cannot.
    fn extra(&self, what: CallExtra, press: &Press, cx: &App) -> AnyElement {
        let c = Theme::of(cx).colors;
        let call = self.models.read(cx).voice.read(cx);
        let off = call.why_off(what);
        let (id, glyph, on) = match what {
            CallExtra::Camera => {
                let on = call.camera() != CameraState::Off;
                let glyph = if on {
                    IconName::CameraOff
                } else {
                    IconName::Camera
                };
                ("voice-camera", glyph, on)
            }
            CallExtra::Screen => {
                let on = call.screen() != ScreenShareState::Off;
                let glyph = if on {
                    IconName::MonitorOff
                } else {
                    IconName::Monitor
                };
                ("voice-screen", glyph, on)
            }
            CallExtra::Music => {
                let on = call.music() != SoundShareState::Off;
                ("voice-music", IconName::Music, on)
            }
        };
        let press = Rc::clone(press);
        let mark = (self.calls.as_ref())
            .filter(|_| what == CallExtra::Screen)
            .map(|calls| calls.share_button.read(cx).mark(cx));
        button(id, glyph, extra_text(what, on, off), cx)
            .relative()
            .children(mark)
            .map(|d| {
                if on {
                    d.bg(c.red.opacity(0.2)).text_color(c.text_danger)
                } else {
                    d.bg(c.bg_active).text_color(c.text_muted)
                }
            })
            .map(|d| {
                if off.is_some() {
                    return d.opacity(0.5);
                }
                d.cursor_pointer()
                    .when(!on, |d| {
                        d.hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
                    })
                    .on_click(move |_, window, cx| press(window, cx))
            })
            .into_any_element()
    }

    /// The row, for the call of `session`.
    pub(super) fn controls(&self, session: SessionId, cx: &App) -> gpui::Div {
        let c = Theme::of(cx).colors;
        let chat = Rc::clone(&self.chat);
        let leave = button("voice-leave", IconName::Phone, Key::VoicePanelLeave, cx)
            .text_color(c.text_danger)
            .cursor_pointer()
            .hover(move |s| s.bg(c.red.opacity(0.15)))
            .on_click(move |_, _, cx| chat.leave_voice(session, cx));
        let extras = self.calls.iter().flat_map(|calls| {
            let screen = calls
                .screen
                .as_ref()
                .map(|press| (CallExtra::Screen, press));
            [Some((CallExtra::Camera, &calls.camera)), screen]
                .into_iter()
                .chain([Some((CallExtra::Music, &calls.music))])
                .flatten()
        });
        div()
            .px(px(4.))
            .pt(px(4.))
            .flex()
            .gap(px(4.))
            .children(extras.map(|(what, press)| self.extra(what, press, cx)))
            .child(leave)
    }
}
