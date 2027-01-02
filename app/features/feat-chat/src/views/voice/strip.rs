//! The strip of a narrow window, where the voice panel is folded away with the
//! sidebar (UI-10), and its buttons of what the user shares (UI-184).

use std::rc::Rc;

use gpui::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};
use owncord_client::types::{ScreenShareState, SoundShareState};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::voice::{PhaseTone, phase_line, tone_color};
use owncord_ui::{Key, Text, Theme, pressable};
use owncord_viewmodel::{VoicePanel, format_call_timer};

use super::VoicePanelView;
use crate::views::call::Press;

/// The accent edge at the top of a held call.
fn accent_edge(cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    // G-370: an overlay whose only border is its top one, so the accent
    // follows the rounded corners.
    div()
        .absolute()
        .top(px(-1.))
        .left(px(-1.))
        .right(px(-1.))
        .bottom(px(-1.))
        .rounded(t.radius.lg)
        .border_t_2()
        .border_color(t.colors.accent)
}

fn button((id, glyph, label): (&'static str, IconName, Key), press: Press, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .flex_none()
        .size(px(28.))
        .rounded(t.radius.md)
        .flex()
        .items_center()
        .justify_center()
        .bg(c.accent)
        .text_color(c.on_accent)
        .cursor_pointer()
        .hover(move |s| s.bg(c.accent_hover))
        .tooltip(tooltip(Text::new(label).resolve()))
        .on_click(move |_, window, cx| press(window, cx))
        .child(icon(glyph).size(px(15.)))
        .into_any_element()
}

impl VoicePanelView {
    /// What one line says of the call, with the server it is on.
    pub(super) fn said(&self, panel: &VoicePanel, cx: &App) -> (SharedString, PhaseTone) {
        let (state, tone) = phase_line(panel.phase, panel.session, self.models.read(cx), cx);
        let state = match self.server(cx) {
            Some(server) => server.after(state, cx),
            None => state,
        };
        (state, tone)
    }

    /// The strip: what the panel says in words is the dot's colour and the
    /// tooltip.
    pub(super) fn strip(&self, panel: &VoicePanel, cx: &App) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (state, tone) = self.said(panel, cx);
        let (chat, session) = (Rc::clone(&self.chat), panel.session);
        div()
            .id("voice-strip")
            .debug_selector(|| "voice-strip".into())
            .h(px(40.))
            .max_w(px(280.))
            .min_w_0()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .pl(px(10.))
            .pr(px(4.))
            .rounded(t.radius.md)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .relative()
            .child(accent_edge(cx))
            .text_size(t.text.sm)
            .child(
                div()
                    .id("voice-strip-state")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .tooltip(tooltip(state))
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
                            .child(self.call_name(cx)),
                    )
                    .when(panel.secured, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "voice-strip-secured".into())
                                .flex_none()
                                .text_color(match panel.not_decrypted {
                                    0 => c.text_positive,
                                    _ => c.text_warning,
                                })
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
            .children(self.strip_shares(cx))
            .child(
                owncord_ui::pressable_on(div().id("voice-strip-leave"), c.on_fill)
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

    /// The buttons of what runs: the screen's opens the share card, the
    /// music's stops it, as in the voice panel.
    pub(super) fn strip_shares(&self, cx: &App) -> Vec<AnyElement> {
        let Some(calls) = &self.calls else {
            return Vec::new();
        };
        let voice = self.models.read(cx).voice.read(cx);
        let screen = (calls.screen.as_ref())
            .filter(|_| voice.screen() != ScreenShareState::Off)
            .map(|press| {
                let what = ("voice-strip-screen", IconName::Monitor, Key::ShareButtonOn);
                button(what, Rc::clone(press), cx)
            });
        let music = (voice.music() != SoundShareState::Off).then(|| {
            let what = ("voice-strip-music", IconName::Music, Key::MusicStop);
            button(what, Rc::clone(&calls.music), cx)
        });
        screen.into_iter().chain(music).collect()
    }
}
