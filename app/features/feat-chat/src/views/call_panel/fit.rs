//! What the panel does where room is short: many people scroll.

use gpui::{
    App, FontWeight, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, div, px,
};
use owncord_ui::Theme;

use super::super::shell::ServerShell;
use super::{CallPanel, Shown, face};

/// How many people get a big avatar.
const BIG: usize = 4;

impl CallPanel {
    /// Everybody with their picture; those who do not fit are a scroll away.
    pub(super) fn stage(
        s: &Shown,
        shell: &WeakEntity<ServerShell>,
        cx: &App,
    ) -> gpui::Stateful<gpui::Div> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let size = if s.people.len() > BIG { 48. } else { 72. };
        let people = div()
            .w_full()
            // Centred while they fit; more of them scroll from the first.
            .min_h_full()
            .flex()
            .flex_wrap()
            .items_center()
            .content_center()
            .justify_center()
            .gap(px(12.))
            .children(s.people.iter().map(|p| {
                div()
                    .w(px(size + 52.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .child(face(p, size, c.bg_tertiary, (shell, s.session), cx))
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(p.label()),
                    )
            }));
        div()
            .id("call-stage")
            .debug_selector(|| "call-stage".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .px(t.space.s4)
            .overflow_y_scroll()
            .child(people)
    }
}
