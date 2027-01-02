//! The call above the user bar of a phone (UI-270): its state and how long it
//! lasts, then the buttons of the voice panel.

use gpui::{
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div, px,
};
use owncord_ui::Theme;
use owncord_ui::voice::tone_color;
use owncord_viewmodel::{VoicePanel, format_call_timer};

use super::VoicePanelView;

impl VoicePanelView {
    /// The row, over the full width.
    pub(super) fn phone_row(
        &self,
        panel: &VoicePanel,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (state, tone) = self.said(panel, cx);
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .text_size(t.text.sm)
            .child(
                div()
                    .debug_selector(|| "voice-status".into())
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tone_color(tone, cx))
                    .child(state),
            )
            .child(
                div()
                    .debug_selector(|| "voice-strip-timer".into())
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(format_call_timer(panel.elapsed)),
            );
        div()
            .debug_selector(|| "voice-strip".into())
            .flex()
            .flex_col()
            .px(px(14.))
            .pb(t.space.s1)
            .children(self.calls.as_ref().map(|calls| calls.listening.clone()))
            .children(self.grant_mic(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .child(words)
                    .child(self.controls(panel.session, cx).flex_none().w(px(212.))),
            )
    }
}
