//! What a message says on one line of plain words: a reply's quote, a search
//! result, the preview in a dialog.

use gpui::{App, EntityId, SharedString};
use owncord_ui::{Key, RichText, Text, TimestampStyle, invite_text, timestamp_text};
use owncord_viewmodel::autocomplete::named_mentions;
use owncord_viewmodel::search::plain_lines;
use owncord_viewmodel::{StandIns, ViewModels, now_unix, one_plain_line, plain_line, told_times};

use super::rich::{NameIndex, RelativeClock, relative_lasts};

/// Says a `<t:unix:style>` in words.
pub(super) type SayTime<'a> = &'a dyn Fn(i64, TimestampStyle) -> SharedString;

/// Times as the reader set them. The view in `on` is drawn again when a
/// relative one it shows moves on.
pub(super) fn say_time<'a>(
    m: &'a ViewModels,
    on: Option<(&'a RelativeClock, EntityId)>,
    cx: &'a App,
) -> impl Fn(i64, TimestampStyle) -> SharedString + 'a {
    move |unix, style| {
        let now = now_unix();
        if style == TimestampStyle::Relative
            && let Some((clock, view)) = on
            && let Some(lasts) = relative_lasts(unix, now)
        {
            clock.redraw_in(lasts, view, cx);
        }
        timestamp_text(unix, style, m.tz(), m.times.read(cx), now)
    }
}

/// What `line` makes of the words that stand for a spoiler and, while the
/// viewer is `streaming`, for a pasted invite: that one names its server, and
/// reads as the message then shows it.
fn with_words<R>(streaming: bool, line: impl FnOnce(StandIns<'_>) -> R) -> R {
    let spoiler = Text::new(Key::NoticeSpoiler).resolve();
    let invite = streaming.then(|| invite_text(None));
    line(StandIns {
        spoiler: &spoiler,
        invite: invite.as_deref(),
    })
}

/// `content` (markup) as one line of words, with its mentions by name.
pub(super) fn plain_text(
    content: &str,
    names: &NameIndex,
    streaming: bool,
    time: SayTime<'_>,
) -> String {
    worded(&line_of(content, streaming), names, time)
}

/// `content` (markup) as one line of words; mentions and times stay tokens.
pub(super) fn line_of(content: &str, streaming: bool) -> String {
    with_words(streaming, |words| plain_line(content, words))
}

/// [`line_of`] for a text that is parsed already.
pub(super) fn one_line(rich: &RichText, streaming: bool) -> String {
    with_words(streaming, |words| one_plain_line(rich, words))
}

/// `content` (markup) as lines of words, without its spoilers.
pub(super) fn lines(content: &str, streaming: bool) -> String {
    with_words(streaming, |words| {
        let spoiler = "";
        plain_lines(content, StandIns { spoiler, ..words })
    })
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
            plain_text("**<@7>** at\n<t:1700000000:R>", &names, false, &time),
            "@Ana at [1700000000 Relative]"
        );
    }

    /// While streaming, a preview names no server either.
    #[test]
    fn an_invite_names_its_server_unless_streaming() {
        let text = "||a|| owncord://invite/ab?host=chat.example";
        assert_eq!(line_of(text, false), text.replace("||a||", "Spoiler"));
        assert_eq!(line_of(text, true), "Spoiler Join with an invite link");
        let rich = owncord_ui::parse_markup(text);
        assert_eq!(one_line(&rich, true), line_of(text, true));

        // As code it stays text, and names no server either.
        let code = "`owncord://invite/ab?host=chat.example` x";
        let shown = "owncord://invite/ab?host=chat.example x";
        assert_eq!(line_of(code, false), shown);
        assert_eq!(line_of(code, true), "Join with an invite link x");
    }
}
