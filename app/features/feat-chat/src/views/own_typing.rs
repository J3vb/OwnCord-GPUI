//! Which changes of a composer's text are the viewer's.

/// The last text a composer was seen with. A composer also reports a change
/// when the view itself puts a draft back or clears it; only a change to a
/// text the view did not put there is an edit: it is kept as the draft and
/// tells the others the viewer types.
#[derive(Debug, Default)]
pub(crate) struct OwnTyping {
    seen: String,
}

impl OwnTyping {
    /// The view put `text` in the composer.
    pub(crate) fn put(&mut self, text: &str) {
        text.clone_into(&mut self.seen);
    }

    /// The composer reports a change and now holds `text`: whether the
    /// viewer edited it.
    pub(crate) fn edited(&mut self, text: &str) -> bool {
        if self.seen == text {
            return false;
        }
        self.put(text);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_text_the_viewer_wrote_counts() {
        let mut o = OwnTyping::default();
        o.put("draft");
        assert!(!o.edited("draft"), "a restored draft");
        assert!(o.edited("draft!"));
        assert!(!o.edited("draft!"), "nothing changed");
        assert!(o.edited(""), "emptied");
        assert!(o.edited("d"));
        o.put("");
        assert!(o.edited("d"), "the same text again after a send");
    }
}
