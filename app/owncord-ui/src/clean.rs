//! Texts that somebody else wrote, made safe to draw.

use gpui::SharedString;
use owncord_text::{PlainTextLimits, sanitize_plain};

/// A short string from the server, made safe to draw: one line, capped,
/// without direction overrides.
pub fn label_text(s: &str) -> SharedString {
    line_text(s, PlainTextLimits::NAME.max_chars)
}

/// [`label_text`] for a line that may have `max_chars` characters.
pub fn line_text(s: &str, max_chars: usize) -> SharedString {
    let limits = PlainTextLimits {
        max_chars,
        ..PlainTextLimits::NAME
    };
    sanitize_plain(s, limits).into_owned().into()
}

/// A longer text from the server, made safe to draw: its lines stay, and
/// nothing in it turns the text around.
pub fn body_text(s: &str) -> SharedString {
    sanitize_plain(s, PlainTextLimits::TEXT).into_owned().into()
}
