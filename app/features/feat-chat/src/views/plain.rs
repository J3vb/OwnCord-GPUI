//! What a message says on one line of plain words: a reply's quote, a search
//! result, the preview in a dialog.

use gpui::{App, SharedString};
use owncord_ui::{Key, Text, TimestampStyle, timestamp_text};
use owncord_viewmodel::autocomplete::named_mentions;
use owncord_viewmodel::{ViewModels, now_unix, plain_line, told_times};

use super::rich::NameIndex;

/// Says a `<t:unix:style>` in words.
pub(super) type SayTime<'a> = &'a dyn Fn(i64, TimestampStyle) -> SharedString;

/// Times as the reader set them.
pub(super) fn say_time<'a>(
    m: &'a ViewModels,
    cx: &'a App,
) -> impl Fn(i64, TimestampStyle) -> SharedString + 'a {
    |unix, style| timestamp_text(unix, style, m.tz(), m.times.read(cx), now_unix())
}

/// `content` (markup) as one line of words, with its mentions by name.
pub(super) fn plain_text(content: &str, names: &NameIndex, time: SayTime<'_>) -> String {
    worded(&one_line(content), names, time)
}

/// `content` (markup) as one line of words; mentions and times stay tokens.
pub(super) fn one_line(content: &str) -> String {
    plain_line(content, &Text::new(Key::NoticeSpoiler).resolve())
}

/// `line` with its mentions by name.
pub(super) fn named(line: &str, names: &NameIndex) -> String {
    named_mentions(line, |token| names.token_name(token)).0
}

/// `line` with its mentions by name and its times in words.
pub(super) fn worded(line: &str, names: &NameIndex, time: SayTime<'_>) -> String {
    told_times(named(line, names), time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_shows_names_and_times() {
        let names = NameIndex::for_tests(None, &[(7, "Ana")]);
        let time = |unix, style| format!("[{unix} {style:?}]").into();
        assert_eq!(
            plain_text("**<@7>** at\n<t:1700000000:R>", &names, &time),
            "@Ana at [1700000000 Relative]"
        );
    }
}
