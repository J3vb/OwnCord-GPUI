//! What was typed in a window and not sent. Escape closes such a window at
//! once, so the text waits here for the next window about the same thing. It
//! stays in memory only, one text for each kind of window.

use std::collections::HashMap;

use gpui::{App, BorrowAppContext as _, Global};

/// Which window a text belongs to: its kind, and what it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptAs {
    kind: &'static str,
    about: String,
}

#[derive(Default)]
struct Kept(HashMap<&'static str, (String, String)>);

impl Global for Kept {}

impl KeptAs {
    /// A window of `kind` about `about`, which names its server too.
    pub fn new(kind: &'static str, about: impl std::fmt::Debug) -> Self {
        let about = format!("{about:?}");
        Self { kind, about }
    }

    /// Keeps `text`, in place of the text of the last window of this kind.
    /// Text of blanks is nothing to keep.
    pub fn keep(&self, text: &str, cx: &mut App) {
        if text.trim().is_empty() {
            return;
        }
        let kept = (self.about.clone(), text.to_owned());
        cx.default_global::<Kept>().0.insert(self.kind, kept);
    }

    /// Takes the kept text out, if there is one about the same thing.
    pub fn take(&self, cx: &mut App) -> Option<String> {
        cx.update_default_global(|kept: &mut Kept, _| {
            let (about, _) = kept.0.get(self.kind)?;
            if *about != self.about {
                return None;
            }
            kept.0.remove(self.kind).map(|(_, text)| text)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn a_text_comes_back_once_and_only_for_its_own_window(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let (one, other) = (KeptAs::new("report", (1, 7)), KeptAs::new("report", (2, 7)));
            assert_eq!(one.take(cx), None);
            one.keep("half a story", cx);
            one.keep("  \n", cx);
            assert_eq!(KeptAs::new("appeal", (1, 7)).take(cx), None);
            assert_eq!(other.take(cx), None);
            assert_eq!(one.take(cx).as_deref(), Some("half a story"));
            assert_eq!(one.take(cx), None);
            one.keep("old", cx);
            other.keep("new", cx);
            assert_eq!(one.take(cx), None);
            assert_eq!(other.take(cx).as_deref(), Some("new"));
        });
    }
}
