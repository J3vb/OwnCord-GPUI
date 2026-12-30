// Modified for OwnCord-GPUI: this file is ours (D-583).

use unicode_properties::{EmojiStatus, UnicodeEmoji};

const TEXT_STYLE: char = '\u{FE0E}';
const EMOJI_STYLE: char = '\u{FE0F}';

/// Whether a cluster is an emoji: it asks for the emoji style, or its first
/// character has that style by itself and the cluster does not ask for text.
pub fn is_emoji(cluster: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::is_emoji;

    #[test]
    fn an_emoji_is_told_from_a_symbol() {
        for emoji in [
            "\u{1F602}",
            "\u{1F44D}\u{1F3FD}",
            "\u{2764}\u{FE0F}",
            "\u{26A1}",
            "\u{1F1E7}\u{1F1EA}",
            "1\u{FE0F}\u{20E3}",
        ] {
            assert!(is_emoji(emoji), "{emoji:?}");
        }
        for text in ["", "1", "#", "a", "\u{2764}", "\u{260E}", "\u{26A1}\u{FE0E}", "\u{304B}"] {
            assert!(!is_emoji(text), "{text:?}");
        }
    }
}
