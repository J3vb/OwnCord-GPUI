//! Buttons on a dark ground over a picture: the same in every theme.

use gpui::{App, ElementId, Hsla, Styled as _, px};
use gpui_kit::component::button::{Button as KitButton, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{Icon as KitIcon, Sizable as _};

use super::{Button, ButtonKind, IconName};
use crate::text::Text;

/// The ground of a round button, and that under the pointer.
pub fn on_dark_fill() -> (Hsla, Hsla) {
    let white = gpui::white();
    (white.opacity(0.14), white.opacity(0.26))
}

impl Button {
    /// White in every theme, for a quiet button on a dark square over a
    /// picture.
    #[must_use]
    pub fn on_dark(mut self, cx: &App) -> Self {
        let white = gpui::white();
        let look = ButtonCustomVariant::new(cx)
            .foreground(white)
            .hover(white.opacity(0.2))
            .active(white.opacity(0.3));
        self.inner = self.inner.custom(look);
        self
    }

    /// A round icon-only button, `size` wide, on such a ground.
    pub fn round_on_dark(
        id: impl Into<ElementId>,
        icon: IconName,
        label: Text,
        size: f32,
        cx: &App,
    ) -> Self {
        // The kit would draw a fill of its own five times as faint.
        let inner = KitButton::new(id)
            .icon(KitIcon::new(icon).with_size(px(18.)))
            .tooltip(label.resolve())
            .size(px(size))
            .rounded(px(size / 2.));
        Self::styled(inner, ButtonKind::Ghost).on_dark(cx)
    }
}
