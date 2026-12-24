//! What the strip of a narrow window has of the voice panel, which is folded
//! away there with the sidebar: its accent edge, and the buttons of what the
//! user shares (UI-184).

use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::types::{ScreenShareState, SoundShareState};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme, pressable};

use super::VoicePanelView;
use crate::views::call::Press;

/// The accent edge at the top of a held call (layout D).
pub(super) fn accent_edge(cx: &App) -> gpui::Div {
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
