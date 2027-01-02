//! Fields that look different from the ones of a form.

use std::rc::Rc;

use gpui::{App, AppContext as _, ElementId, IntoElement, Styled as _, Window, px};
use gpui_kit::component::input::InputState;

use super::TextField;
use crate::theme::Theme;

impl TextField {
    /// A field without a placeholder: the label over it says all.
    pub fn bare(window: &mut Window, cx: &mut App) -> Self {
        Self {
            state: cx.new(|cx| InputState::new(window, cx)),
            locked: Rc::default(),
        }
    }
    /// The field in the bar of a list, `height` high with small words.
    pub fn render_low(&self, id: ElementId, height: f32, cx: &App) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        (self.input(id).min_h(px(height)).px(px(10.)))
            .rounded(t.radius.sm)
            .text_size(t.text.sm)
    }
}
