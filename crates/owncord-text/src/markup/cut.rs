//! The start of a message whose rest is not known: what may still change in
//! it stays hidden.

use super::{blocks, bound_inbound, build, js, parse, parse_bounded, scan};
use crate::rich::{RichText, Run, Style};

/// Parses the start of a message that was cut to `max_chars` characters. A
/// shorter `text` is the whole message ([`parse`]). At that length the rest is
/// not known, so where a spoiler may start one stands for all that follows:
/// also where the writer never closed it.
pub fn parse_cut(text: &str, max_chars: usize) -> RichText {
    if text.chars().count() < max_chars {
        return parse(text);
    }
    // Markers alone do not say yet whether their line goes on with the block
    // above it.
    let marker = |c: char| c.is_ascii_digit() || " >#-*.)".contains(c);
    let text = match text.rsplit_once('\n') {
        Some((above, last)) if last.chars().all(marker) => above,
        _ => text,
    };
    let bounded = bound_inbound(text);
    let parsed = parse_bounded(&bounded, true).filter(|rich| !rest_can_change(&bounded, rich));
    let sure = parsed.and_then(|rich| match open_above(&bounded) {
        Some((above, up_to)) => (!rest_can_change(above, &up_to)).then_some(up_to),
        None => (!last_line_can_change(&bounded, &rich)).then_some(rich),
    });
    match (sure, bounded.split_once("||")) {
        (Some(rich), _) => rich,
        // Whatever its first `||` is, nothing after it is taken in.
        (None, Some((before, _))) => parse(&format!("{before}||\u{2026}||")),
        (None, None) => parse(text),
    }
}

/// The last line of a cut `text` may turn out to be no quote, heading or list
/// (`rest_can_change`): then it goes on with the paragraph above it, or ends
/// the quote it seemed to be in. When the paragraph above leaves a `||` open,
/// the text up to there and its parse. The last line may as well go on with
/// it, so the caller asks [`rest_can_change`] of that too.
fn open_above(text: &str) -> Option<(&str, RichText)> {
    let (above, last) = text.rsplit_once('\n')?;
    let parsed = blocks::starts_block(last).then(|| build(above, true))?;
    if parsed.cut_off {
        Some((above, parsed.finish()?))
    } else {
        None
    }
}

/// Whether that last line hides or shows something else once it is no such
/// line: a mark above it can close in it in one reading only, and take in a
/// `||`.
fn last_line_can_change(text: &str, rich: &RichText) -> bool {
    let last = text.rsplit_once('\n').map_or(text, |(_, last)| last);
    // The end that makes the line plain text.
    let plain = || parse_bounded(&format!("{text}\r"), true);
    blocks::starts_block(last)
        && text.contains("||")
        && plain().is_none_or(|plain| !letters(&plain).eq(letters(rich)))
}

/// What `rich` says, without what can be markup, and whether it is hidden.
fn letters(rich: &RichText) -> impl Iterator<Item = (char, bool)> {
    let mark = |c: char| c.is_whitespace() || c.is_ascii_punctuation() || c.is_ascii_digit();
    rich.runs().iter().flat_map(move |run| {
        let said = rich.run_text(run).chars().filter(move |c| !mark(*c));
        said.map(|c| (c, run.spoiler.is_some()))
    })
}

/// Whether what follows a cut `text`, parsed as `rich`, can change what its
/// `||` mean: a backtick can turn out to start or end code, a `<` can turn out
/// to start a link, a mark that is open before a spoiler can still close and
/// pair what is in it another way, and a line with a character that JavaScript's `.` does not
/// match is no quote, heading or list.
fn rest_can_change(text: &str, rich: &RichText) -> bool {
    let open_code =
        |run: &Run| !run.style.contains(Style::CODE) && rich.run_text(run).contains('`');
    text.ends_with('`')
        || !text.matches("```").count().is_multiple_of(2)
        || scan::angle_url_open(text)
        || rich.runs().iter().any(open_code)
        || rich.links().iter().any(|l| l.target.contains('`'))
        || open_mark(text, rich)
        || !js::dot_matches_all(&text.replace('\n', ""))
}

/// Whether the block that may go on, the last one, shows something behind a
/// spoiler while a mark before that one did not close, or while `text` ends
/// with a mark that can get longer.
fn open_mark(text: &str, rich: &RichText) -> bool {
    const MARKS: [char; 3] = ['*', '_', '~'];
    let last = rich.blocks().last().map_or(0, |b| b.first_run as usize);
    let runs = rich.runs().get(last..).unwrap_or_default();
    let open = |run: &Run| {
        run.spoiler.is_none()
            && !run.style.contains(Style::CODE)
            && rich.run_text(run).contains(MARKS)
    };
    let longer = text.ends_with(MARKS);
    let mut behind = (runs.iter())
        .skip_while(|run| !longer && !open(run))
        .skip_while(|run| run.spoiler.is_none());
    behind.any(|run| run.spoiler.is_none())
}
