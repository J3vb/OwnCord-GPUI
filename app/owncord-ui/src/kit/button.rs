//! More ways to press a [`Button`].

use gpui::{App, ElementId, ParentElement as _, Styled as _, Window, px};
use gpui_kit::component::button::Button as KitButton;

use super::{Button, ButtonKind, IconName, icon};
use crate::text::Text;
use crate::theme::Theme;

impl Button {
    /// A quiet square button `side` px wide with an icon of `glyph` px, both
    /// smaller or larger than the kit's own steps; `label` names it. A finger
    /// gets more to press.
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
            .size(Theme::of(cx).layout.row(px(side)))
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

    /// `height` high on `ground` with a thin line around it, as the buttons
    /// around the tiles of a call.
    #[must_use]
    pub fn boxed(self, height: f32, ground: gpui::Hsla, cx: &App) -> Self {
        let mut button = self.outlined(false, cx).high(height, cx);
        button.inner = button.inner.bg(ground);
        button
    }

    /// Looks like a field beside it, `height` high: for a choice in the bar
    /// of a list.
    #[must_use]
    pub fn as_field(self, height: f32, cx: &App) -> Self {
        let t = Theme::of(cx);
        let mut button = self.small().outlined(false, cx);
        button.inner = (button.inner.h(px(height)).px(px(10.)))
            .rounded(t.radius.sm)
            .bg(t.colors.bg_input);
        button
    }

    /// `height` high, with strong words.
    #[must_use]
    pub fn high(mut self, height: f32, cx: &App) -> Self {
        let t = Theme::of(cx);
        self.inner = self
            .inner
            .h(px(height))
            .px(px(10.))
            .rounded(t.radius.sm)
            .font_weight(gpui::FontWeight::SEMIBOLD);
        self
    }

    /// A small one with an icon and small words on `ground`, for in a line of
    /// text.
    #[must_use]
    pub fn fine(self, ground: gpui::Hsla, cx: &App) -> Self {
        let t = Theme::of(cx);
        let mut button = self.tiny();
        button.inner = button
            .inner
            .h(px(24.))
            .px(t.space.s2)
            .rounded(t.radius.sm)
            .bg(ground);
        button
    }

    /// `side` px of room on the left and the right of its words.
    #[must_use]
    pub fn roomy(mut self, side: f32) -> Self {
        self.inner = self.inner.px(px(side));
        self
    }

    /// `width` px wide whatever it holds.
    #[must_use]
    pub fn slim(mut self, width: f32) -> Self {
        self.inner = self.inner.w(px(width)).min_w_0().p_0();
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
