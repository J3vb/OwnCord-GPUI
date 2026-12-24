//! Which `@`, `#`, `:` or `/` token sits before the caret (UI-30). The rules
//! follow the current client's composer (`Client/src/features/messaging/composer`).

use super::MIN_EMOJI_QUERY;

const MAX_MENTION_QUERY: usize = 64;

pub(super) const MAX_CHANNEL_QUERY: usize = 64;

const MAX_EMOJI_QUERY: usize = 32;

/// What opened the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// `@`: members, roles, `@everyone` and `@here`.
    Mention,
    /// `#`: channels.
    Channel,
    /// `:`: emoji.
    Emoji,
    /// `/` and letters as the whole text: the built-in commands.
    Command,
}

/// The token before the caret that the list completes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    /// What opened it.
    pub trigger: Trigger,
    /// The text typed after the trigger character.
    pub query: String,
    /// Byte offset of the trigger character in the text; an insert replaces
    /// from here to the caret.
    pub start: usize,
}

/// The token that ends at the caret, given the text before it. A mention
/// query with a space ("@John D") counts only while `spaced_matches` says it
/// still finds someone, so "@bob how are you" stays plain text.
pub fn active_token(before_caret: &str, spaced_matches: impl Fn(&str) -> bool) -> Option<Token> {
    mention_token(before_caret, spaced_matches)
        .or_else(|| channel_token(before_caret))
        .or_else(|| emoji_token(before_caret))
}

/// The command being typed: all of the box's text is a `/` and letters, with
/// the caret at the end.
pub fn command_token(text: &str, before_caret: &str) -> Option<Token> {
    let query = text.strip_prefix('/')?;
    let typing = text == before_caret && query.chars().all(|c| c.is_ascii_alphabetic());
    typing.then(|| token(Trigger::Command, query, 0))
}

/// The trigger character `c` closest to the end, with the text after it.
fn last_trigger(text: &str, c: char) -> Option<(usize, &str)> {
    let (before, after) = text.rsplit_once(c)?;
    Some((before.len(), after))
}

pub(super) fn char_before(text: &str, at: usize) -> Option<char> {
    text.get(..at)?.chars().next_back()
}

fn token(trigger: Trigger, query: &str, start: usize) -> Token {
    Token {
        trigger,
        query: query.to_owned(),
        start,
    }
}

/// `@` at a boundary the server's mention rule allows: not after a letter,
/// digit, `_` or `@` ("mail@dom" is not a mention).
fn mention_token(text: &str, spaced_matches: impl Fn(&str) -> bool) -> Option<Token> {
    let (at, query) = last_trigger(text, '@')?;
    if char_before(text, at).is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '@') {
        return None;
    }
    let len = query.chars().count();
    let plain = len <= MAX_MENTION_QUERY
        && query
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if plain {
        return Some(token(Trigger::Mention, query, at));
    }
    let spaced = len < MAX_MENTION_QUERY
        && query.chars().next().is_some_and(|c| !c.is_whitespace())
        && !query.contains('\n')
        && query.chars().any(char::is_whitespace);
    (spaced && spaced_matches(query)).then(|| token(Trigger::Mention, query, at))
}

/// `#` only at the start or after whitespace ("C#", "issue#12" stay text).
fn channel_token(text: &str) -> Option<Token> {
    let (at, query) = last_trigger(text, '#')?;
    if char_before(text, at).is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    let ok = query.chars().count() <= MAX_CHANNEL_QUERY && query.chars().all(channel_char);
    ok.then(|| token(Trigger::Channel, query, at))
}

pub(super) fn channel_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-')
}

/// `:` only at the start or after whitespace ("10:30", "http://" stay
/// text), with at least [`MIN_EMOJI_QUERY`] characters after it.
fn emoji_token(text: &str) -> Option<Token> {
    let (at, query) = last_trigger(text, ':')?;
    if char_before(text, at).is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    let ok = (MIN_EMOJI_QUERY..=MAX_EMOJI_QUERY).contains(&query.len())
        && query.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    ok.then(|| token(Trigger::Emoji, query, at))
}
