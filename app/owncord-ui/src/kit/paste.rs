//! What Ctrl+V brings to a message box that also takes pictures and files.

use gpui::{App, ClipboardItem, Div, InteractiveElement as _, OfferedImage, Stateful, Window};

use super::{ComposerEditor, Paste};

/// What is pasted, for a box that may take more than text.
pub enum Pasting<'a> {
    /// All of it is here.
    Here(&'a ClipboardItem),
    /// A picture another program is still handing over.
    Coming(OfferedImage),
}

impl ComposerEditor {
    /// Shows `on_paste` what is pasted before the field gets it: `true` takes
    /// it, `false` pastes its text.
    pub(super) fn taking_pastes(
        &self,
        around: Stateful<Div>,
        on_paste: impl Fn(Pasting<'_>, &mut Window, &mut App) -> bool + 'static,
    ) -> Stateful<Div> {
        let composer = self.clone();
        around.capture_action(move |_: &Paste, window, cx| {
            let here = cx.read_from_clipboard();
            let nothing_here = here.is_none();
            let mut taken =
                (here.as_ref()).is_some_and(|item| on_paste(Pasting::Here(item), window, cx));
            if !taken {
                let text = here.and_then(|item| item.text());
                taken = match text.filter(|t| !t.trim().is_empty()) {
                    Some(text) => composer.paste_text(text, window, cx),
                    None => (cx.read_offered_image())
                        .is_some_and(|picture| on_paste(Pasting::Coming(picture), window, cx)),
                };
            }
            // The field could only look for the same again, and wait again for
            // a program that does not answer.
            if taken || nothing_here {
                cx.stop_propagation();
            }
        })
    }

    /// Pastes `text` as the field does, which would read the clipboard again;
    /// `false` leaves it to the field: one that is locked or has several carets.
    fn paste_text(&self, text: String, window: &mut Window, cx: &mut App) -> bool {
        self.state.update(cx, |s, cx| {
            if !s.is_editable() || s.selections().len() != 1 {
                return false;
            }
            s.replace(text, window, cx);
            // Scrolls to the caret.
            let caret = s.selected_range();
            s.set_selected_range(caret, cx);
            true
        })
    }
}
