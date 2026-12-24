//! The ground of a message row: under the mouse, picked, or mentioning the
//! reader.

use gpui::{
    Div, InteractiveElement as _, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};

use crate::theme::Colors;

pub(super) fn tinted(row: Div, highlight: bool, picked: bool, lit: bool, c: Colors) -> Div {
    if !highlight {
        return row
            .when(picked || lit, |d| d.bg(c.modifier_hover))
            .hover(move |s| s.bg(c.modifier_hover));
    }
    row.bg(c.yellow.opacity(if lit { 0.12 } else { 0.08 }))
        .hover(move |s| s.bg(c.yellow.opacity(0.12)))
        .child(
            div()
                .debug_selector(|| "mention-row".into())
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(2.))
                .bg(c.yellow),
        )
}
