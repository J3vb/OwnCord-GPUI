// Modified for OwnCord-GPUI: this file is ours (D-583).

use std::ops::Range;

use unicode_properties::{EmojiStatus, UnicodeEmoji};
use unicode_segmentation::UnicodeSegmentation;

const TEXT_STYLE: char = '\u{FE0E}';
const EMOJI_STYLE: char = '\u{FE0F}';

/// Whether a cluster is an emoji: it asks for the emoji style, or its first
/// character has that style by itself and the cluster does not ask for text.
/// The same as `font/emoji.rs` in our `cosmic-text`, for Linux.
fn is_emoji(cluster: &str) -> bool {
    let mut chars = cluster.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    match chars.next() {
        Some(TEXT_STYLE) => false,
        Some(EMOJI_STYLE) => true,
        _ => matches!(
            first.emoji_status(),
            EmojiStatus::EmojiPresentation
                | EmojiStatus::EmojiPresentationAndModifierBase
                | EmojiStatus::EmojiPresentationAndEmojiComponent
                | EmojiStatus::EmojiPresentationAndModifierAndEmojiComponent
        ),
    }
}

/// Where the emoji of `text` are, in UTF-16 units; emoji in a row are one
/// range.
pub(crate) fn emoji_ranges(text: &str) -> Vec<Range<u32>> {
    let mut ranges: Vec<Range<u32>> = Vec::new();
    // Each emoji has a character outside ASCII; most lines have none.
    if text.is_ascii() {
        return ranges;
    }
    let mut at = 0;
    for cluster in text.graphemes(true) {
        let end = at + cluster.encode_utf16().count() as u32;
        if is_emoji(cluster) {
            match ranges.last_mut() {
                Some(last) if last.end == at => last.end = end,
                _ => ranges.push(at..end),
            }
        }
        at = end;
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::{emoji_ranges, is_emoji};

    #[test]
    fn an_emoji_is_told_from_a_symbol() {
        for emoji in [
            "\u{1F602}",
            "\u{1F44D}\u{1F3FD}",
            "\u{263A}\u{FE0F}",
            "\u{26A1}",
            "\u{1F1E7}\u{1F1EA}",
            "1\u{FE0F}\u{20E3}",
        ] {
            assert!(is_emoji(emoji), "{emoji:?}");
        }
        for text in [
            "",
            "1",
            "#",
            "a",
            "\u{263A}",
            "\u{26A1}\u{FE0E}",
            "\u{304B}",
        ] {
            assert!(!is_emoji(text), "{text:?}");
        }
    }

    #[test]
    fn emoji_are_found_in_utf16() {
        assert_eq!(emoji_ranges("plain 1 #"), []);
        assert_eq!(emoji_ranges("caf\u{E9} \u{2665}"), []);
        assert_eq!(emoji_ranges("\u{E9} \u{1F602}\u{263A}\u{FE0F}!"), [2..6]);
        assert_eq!(emoji_ranges("1\u{FE0F}\u{20E3} \u{1F602}"), [0..3, 4..6]);
    }
}
