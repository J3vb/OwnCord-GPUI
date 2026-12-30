//! What the reader opened in a message: spoilers in its text, files marked
//! as a spoiler and unfolded file previews.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::ScrollHandle;
use owncord_ui::RichText;

/// What the reader opened in one message.
#[derive(Default)]
pub(crate) struct Opened {
    /// The spoilers of its text, by their number in it, with that text: an
    /// edit can put something else under the same number.
    spoilers: Option<(RichText, Rc<HashSet<u32>>)>,
    /// Its files, by id.
    files: HashSet<String>,
    /// Its unfolded previews, by file id, each with where it is scrolled to.
    unfolded: HashMap<String, ScrollHandle>,
}

impl Opened {
    /// The open spoilers of `text`, the message's text now.
    pub(crate) fn in_text(&self, text: &RichText) -> Rc<HashSet<u32>> {
        match &self.spoilers {
            Some((of, open)) if of == text => Rc::clone(open),
            _ => Rc::default(),
        }
    }

    /// Opens spoiler `id` of `text`.
    pub(crate) fn open_spoiler(&mut self, text: &RichText, id: u32) {
        let mut open = self.in_text(text);
        Rc::make_mut(&mut open).insert(id);
        self.spoilers = Some((text.clone(), open));
    }

    /// Whether the file `id` is uncovered.
    pub(crate) fn has_file(&self, id: &str) -> bool {
        self.files.contains(id)
    }

    /// Uncovers the file `id`.
    pub(crate) fn open_file(&mut self, id: &str) {
        self.files.insert(id.to_owned());
    }

    /// Where the preview of the file `id` is scrolled to, if it is unfolded.
    pub(crate) fn unfolded(&self, id: &str) -> Option<ScrollHandle> {
        self.unfolded.get(id).cloned()
    }

    /// Unfolds the preview of the file `id`, at its first line, or folds it.
    pub(crate) fn toggle_fold(&mut self, id: &str) {
        if self.unfolded.remove(id).is_none() {
            self.unfolded.insert(id.to_owned(), ScrollHandle::new());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_closes_the_spoilers_of_a_text() {
        let text = owncord_ui::parse_markup("||a|| and ||b||");
        let mut opened = Opened::default();
        assert!(opened.in_text(&text).is_empty());
        opened.open_spoiler(&text, 0);
        opened.open_spoiler(&text, 1);
        opened.open_file("one");
        // The same text, read again.
        let again = owncord_ui::parse_markup("||a|| and ||b||");
        assert_eq!(*opened.in_text(&again), HashSet::from([0, 1]));

        let edited = owncord_ui::parse_markup("||c|| and ||b||");
        assert!(opened.in_text(&edited).is_empty());
        opened.open_spoiler(&edited, 1);
        assert_eq!(*opened.in_text(&edited), HashSet::from([1]));
        assert!(opened.has_file("one") && !opened.has_file("two"));
    }
}
