//! A message's text as one line of words: a reply's quote, a hit of the
//! search and what a dialog says about a message.

use owncord_ui::{Key, RichText, Text, invite_text};
use owncord_viewmodel::autocomplete::named_mentions;
use owncord_viewmodel::search::plain_lines;
use owncord_viewmodel::{Preview, StandIns, hit_preview, one_plain_line, plain_line};

use super::rich::NameIndex;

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

/// `content` (markup) as one line of words, with mentions by name.
pub(super) fn plain_text(content: &str, names: &NameIndex, streaming: bool) -> String {
    let line = with_words(streaming, |words| plain_line(content, words));
    named(&line, names)
}

/// `rich` as one line of words, its mentions not yet named.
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

/// What a hit of the search shows of its message `content`.
pub(super) fn hit_line(content: &str, terms: &[String], streaming: bool) -> Preview {
    with_words(streaming, |words| hit_preview(content, terms, words))
}

pub(super) fn named(line: &str, names: &NameIndex) -> String {
    named_mentions(line, |token| names.token_name(token)).0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// While streaming, a preview and a hit name no server either.
    #[test]
    fn an_invite_names_its_server_unless_streaming() {
        let text = "||a|| owncord://invite/ab?host=chat.example";
        let reads = |streaming| {
            let hit = hit_line(text, &[], streaming).text;
            assert_eq!(hit, plain_text(text, &NameIndex::default(), streaming));
            hit
        };
        assert_eq!(reads(false), text.replace("||a||", "Spoiler"));
        assert_eq!(reads(true), "Spoiler Join with an invite");

        // As code it stays text, and names no server either.
        let code = "`owncord://invite/ab?host=chat.example` x";
        let reads = |streaming| plain_text(code, &NameIndex::default(), streaming);
        assert_eq!(reads(false), "owncord://invite/ab?host=chat.example x");
        assert_eq!(reads(true), "Join with an invite x");
    }
}
