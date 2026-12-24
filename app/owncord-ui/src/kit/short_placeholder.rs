//! A placeholder that is too long for its field ends in "…". The kit draws it
//! as it is and the field's edge cuts it off.

use gpui::{App, IntoElement, ParentElement as _, SharedString};
use gpui::{Styled as _, TruncateFrom, Window, canvas, div};
use gpui_kit::component::{Size, StyleSized as _};

use super::ComposerEditor;
use crate::Text;

impl ComposerEditor {
    /// Replaces the placeholder.
    pub fn set_placeholder(&self, placeholder: Text, window: &mut Window, cx: &mut App) {
        let words = placeholder.resolve();
        if self.placeholder.replace(words.clone()) != words {
            self.state
                .update(cx, |s, cx| s.set_placeholder(words, window, cx));
        }
    }

    /// The placeholder of the empty field, also what does not fit.
    pub fn placeholder(&self, _: &App) -> SharedString {
        self.placeholder.borrow().clone()
    }

    /// As much of the placeholder as the field shows.
    #[cfg(feature = "test-support")]
    pub fn placeholder_drawn(&self, cx: &App) -> SharedString {
        self.state.read(cx).presentation().placeholder().clone()
    }
}

/// Gives the field as much of its placeholder as fits, once it is laid out.
/// Goes after the field, in the same parent.
pub(super) fn fit(editor: &ComposerEditor) -> impl IntoElement + use<> {
    let editor = editor.clone();
    let measure = canvas(
        |_, _, _| (),
        move |_, (), window, cx| {
            let Some(words) = fitting(&editor, window, cx) else {
                return;
            };
            // A change made while drawing is not drawn.
            window.defer(cx, move |window, cx| {
                editor
                    .state
                    .update(cx, |s, cx| s.set_placeholder(words, window, cx));
            });
        },
    );
    // The size of the field's text.
    div()
        .absolute()
        .size_0()
        .input_text_size(Size::Medium)
        .child(measure.size_0())
}

/// What the field is to show, if it shows something else now.
fn fitting(editor: &ComposerEditor, window: &Window, cx: &App) -> Option<SharedString> {
    let state = editor.state.read(cx);
    if !state.value().is_empty() {
        return None;
    }
    let width = state.text_bounds()?.size.width;
    let whole = editor.placeholder.borrow().clone();
    let style = window.text_style();
    let size = style.font_size.to_pixels(window.rem_size());
    let mut wrapper = cx.text_system().line_wrapper(style.font(), size);
    let runs = [style.to_run(whole.len())];
    let (fits, _) = wrapper.truncate_line(whole, width, "…", &runs, TruncateFrom::End);
    (fits != *state.presentation().placeholder()).then_some(fits)
}
