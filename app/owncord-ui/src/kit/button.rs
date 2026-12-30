//! More ways to press a [`Button`].

use gpui::{App, ElementId, ParentElement as _, Styled as _, Window, px};
use gpui_kit::component::button::Button as KitButton;

use super::{Button, ButtonKind, IconName, icon};
use crate::text::Text;
use crate::theme::Theme;

impl Button {
    /// A quiet square button `side` px wide with an icon of `glyph` px, both
    /// smaller or larger than the kit's own steps; `label` names it.
    pub fn tool(
        id: impl Into<ElementId>,
        glyph: IconName,
        label: Text,
        (side, size): (f32, f32),
        cx: &App,
    ) -> Self {
        let inner = KitButton::new(id)
            .tooltip(label.resolve())
            .flex_none()
            .size(px(side))
            .p_0()
            .text_color(Theme::of(cx).colors.text_muted)
            .child(icon(glyph).size(px(size)));
        Self::styled(inner, ButtonKind::Ghost)
    }

    /// Whether what the button opens is open: lit, with a bright icon.
    #[must_use]
    pub fn lit(self, on: bool, cx: &App) -> Self {
        if on {
            self.label_color(Theme::of(cx).colors.header_primary)
                .selected(true)
        } else {
            self
        }
    }

    /// Draws a thin line in the colour of a control around it, broken when
    /// `dashed`.
    #[must_use]
    pub fn outlined(mut self, dashed: bool, cx: &App) -> Self {
        let line = Theme::of(cx).colors.border_control;
        self.inner = self.inner.border_1().border_color(line);
        if dashed {
            self.inner = self.inner.border_dashed();
        }
        self
    }

    /// Whether what the button switches is on: lit, with a thicker line in the
    /// colour of its icon, so it does not rest on colour alone.
    #[must_use]
    pub fn pressed(self, on: bool, cx: &App) -> Self {
        let mut button = self.lit(on, cx);
        if on {
            let line = Theme::of(cx).colors.header_primary;
            button.inner = button.inner.border_2().border_color(line);
        }
        button
    }

    /// As [`Self::on_click`], but the second press of a double click does
    /// nothing: for a button that takes its own row away, where the next row's
    /// button lies under the pointer by then.
    #[must_use]
    pub fn on_first_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.inner = self.inner.on_click(move |click, w, cx| {
            if click.click_count() <= 1 {
                f(w, cx);
            }
        });
        self
    }
}
