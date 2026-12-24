//! The small picture of a theme's surfaces and accent on its tile.

use gpui::{Div, ParentElement as _, Styled as _, div, px};
use owncord_ui::theme::ThemeTokens;

pub(super) fn theme_swatch(p: ThemeTokens) -> Div {
    div()
        .flex_1()
        .h_full()
        .flex()
        .bg(p.colors.bg_tertiary)
        .child(div().w(px(14.)).h_full().bg(p.colors.bg_secondary))
        .child(
            div()
                .flex_1()
                .p(px(5.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .bg(p.colors.bg_primary)
                .child(
                    div()
                        .h(px(4.))
                        .w(px(28.))
                        .rounded_full()
                        .bg(p.colors.text_normal),
                )
                .child(
                    div()
                        .h(px(4.))
                        .w(px(20.))
                        .rounded_full()
                        .bg(p.colors.text_muted),
                )
                .child(
                    div()
                        .h(px(6.))
                        .w(px(16.))
                        .rounded_full()
                        .bg(p.colors.accent),
                ),
        )
}
