//! The way back to the call from the voice panel.
//!
//! After J3vb/OwnCord `Client/src/features/voice/VoiceWidget.ts`
//! (`createChannelLink`, AGPL-3.0).

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div,
};
use owncord_ui::kit::tooltip;
use owncord_ui::{Key, Text, Theme};

use super::VoicePanelView;

impl VoicePanelView {
    /// The channel's name, which leads back to the call: its view, or the
    /// conversation of a direct call.
    pub(super) fn call_link(&self, name: SharedString, cx: &App) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let (models, ink) = (self.models.clone(), t.colors.text_normal);
        owncord_ui::pressable(div().id("voice-name"), cx)
            .debug_selector(|| "voice-name".into())
            .min_w_0()
            .truncate()
            .rounded(t.radius.sm)
            .underline()
            .cursor_pointer()
            .hover(move |s| s.text_color(ink))
            .tooltip(tooltip(Text::new(Key::VoiceGoToCall).resolve()))
            .on_click(move |_, _, cx| models.update(cx, |m, cx| m.open_call(cx)))
            .child(name)
    }
}
