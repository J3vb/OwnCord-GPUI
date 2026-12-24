//! One setting's row: its label beside its control, or over it where the
//! window is narrow.

use gpui::{
    AnyElement, App, FontWeight, IntoElement, ParentElement as _, SharedString, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use owncord_ui::{Key, Text, Theme};

use crate::narrow::narrow;
use crate::search::marked;

/// A row's label: app text, or text with a name in it.
pub struct RowLabel(SharedString);

impl From<Key> for RowLabel {
    fn from(key: Key) -> Self {
        Self(Text::new(key).resolve())
    }
}

impl From<SharedString> for RowLabel {
    fn from(text: SharedString) -> Self {
        Self(text)
    }
}

/// A row: label and optional description left, `control` right; where that
/// is too narrow, `control` under them.
pub fn row(
    label: impl Into<RowLabel>,
    description: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let under = narrow(cx);
    let texts = div().min_w_0().flex().flex_col();
    let control = div().child(control);
    let row = div().min_h(px(42.)).py(px(8.)).flex();
    let row = if under {
        row.flex_col().gap(px(8.))
    } else {
        row.items_center().gap(t.space.s4)
    };
    row.child(
        texts
            .when(!under, |d| d.flex_1())
            .child(
                div()
                    .text_size(t.text.sm)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_normal)
                    .child(marked(label.into().0, cx)),
            )
            .children(description.map(|d| {
                div()
                    .mt(px(2.))
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(marked(d, cx))
            })),
    )
    .child(if under {
        control.flex().flex_col().items_start()
    } else {
        control.flex_none()
    })
    .into_any_element()
}
