//! One setting's row on a settings page.

use gpui::{
    AnyElement, App, FontWeight, IntoElement, ParentElement as _, SharedString, Styled as _, div,
    px,
};
use owncord_ui::components::setting_row;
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

/// A [`setting_row`] with the words the search found marked; in a narrow
/// window `control` goes under them.
pub fn row(
    label: impl Into<RowLabel>,
    description: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let label = marked(label.into().0, cx);
    let description = description.map(|d| marked(d, cx));
    setting_row(label, description, control, narrow(cx), cx)
}

/// A control under its name in small capitals, as the current client's
/// Voice & video fields.
pub fn field(label: Key, control: impl IntoElement, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let name = marked(Text::new(label).resolve().to_uppercase().into(), cx);
    let name = div()
        .text_size(t.text.xxs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .child(name);
    let field = div().py(px(8.)).flex().flex_col().gap(px(8.));
    field.child(name).child(control).into_any_element()
}
