//! Buttons on a dark ground over a picture: the same in every theme.

use gpui::{App, ElementId, Hsla, IntoElement, ParentElement as _, Styled as _, px};
use gpui_kit::component::button::{Button as KitButton, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{Icon as KitIcon, Sizable as _};

use super::{Button, ButtonKind, IconName};
use crate::text::Text;

/// The ground of a round button, and that under the pointer.
pub fn on_dark_fill() -> (Hsla, Hsla) {
    let white = gpui::white();
    (white.opacity(0.14), white.opacity(0.26))
}

/// The dark ground of what lies over a picture, the same as in J3vb/OwnCord
/// (AGPL-3.0) `Client/src/styles/tokens.css`.
pub fn scrim() -> Hsla {
    gpui::black().opacity(0.6)
}

/// The darker one: under a name, which must read on any picture.
pub fn scrim_strong() -> Hsla {
    gpui::black().opacity(0.85)
}

impl Button {
    /// A button `side` px high, and as wide when it shows no more than an
    /// icon, for on a [`scrim`]: `label` names it, `face` is what it shows.
    pub fn on_scrim(
        id: impl Into<ElementId>,
        label: Text,
        face: impl IntoElement,
        side: f32,
        cx: &App,
    ) -> Self {
        let inner = KitButton::new(id)
            .tooltip(label.resolve())
            .h(px(side))
            .min_w(px(side))
            .p_0()
            .child(face);
        let mut button = Self::styled(inner, ButtonKind::Ghost);
        // With the scrim below it, the darker one.
        let over = gpui::black().opacity(0.625);
        let look = ButtonCustomVariant::new(cx)
            .foreground(gpui::white())
            .hover(over)
            .active(over);
        button.inner = button.inner.custom(look);
        button
    }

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
