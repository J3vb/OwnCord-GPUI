//! When a change of a composer's text means the viewer is typing.

/// The last text a composer was seen with. A composer also reports a change
/// when the view itself puts a draft back or clears it; only a change to a
/// text the view did not put there tells the others the viewer types.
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
    /// viewer typed. Emptying the box is not typing.
    pub(crate) fn typed(&mut self, text: &str) -> bool {
        if self.seen == text {
            return false;
        }
        self.put(text);
        !text.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_text_the_viewer_wrote_counts() {
        let mut o = OwnTyping::default();
        o.put("draft");
        assert!(!o.typed("draft"), "a restored draft");
        assert!(o.typed("draft!"));
        assert!(!o.typed("draft!"), "nothing changed");
        assert!(!o.typed(""), "emptied");
        assert!(o.typed("d"));
        o.put("");
        assert!(o.typed("d"), "the same text again after a send");
    }
}
