//! A field that shows nothing while it is empty: the label over it says all.

use std::rc::Rc;

use gpui::{App, AppContext as _, Window};
use gpui_kit::component::input::InputState;

use super::TextField;

impl TextField {
    /// A field without a placeholder.
    pub fn bare(window: &mut Window, cx: &mut App) -> Self {
        Self {
            state: cx.new(|cx| InputState::new(window, cx)),
            locked: Rc::default(),
        }
    }
}
