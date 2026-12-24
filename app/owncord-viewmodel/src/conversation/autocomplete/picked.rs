//! The mentions picked from the list, as they are sent and read back.

use super::MentionSuggestion;

/// A mention picked from the list: the text it put in the draft
/// (`@alice`, `@Night Owls`) and the token the server stores for it
/// (`<@7>`, `<@&3>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedMention {
    /// The text in the draft.
    pub text: String,
    /// The id token sent in its place.
    pub token: String,
}

impl PickedMention {
    /// The pick of `suggestion`, `None` for `@everyone` and `@here`, which
    /// are sent as typed.
    pub fn of(suggestion: &MentionSuggestion) -> Option<Self> {
        let token = match suggestion {
            MentionSuggestion::User { id, .. } => format!("<@{id}>"),
            MentionSuggestion::Role { id, .. } => format!("<@&{id}>"),
            MentionSuggestion::Everyone | MentionSuggestion::Here => return None,
        };
        Some(Self {
            text: format!("@{}", suggestion.token()),
            token,
        })
    }
}

/// Whether a span ends at `end` of `content`: the next character does not
/// carry the name on (a letter, digit, `_` or `@`, or dots and dashes
/// followed by one of the first three).
fn span_ends(content: &str, end: usize) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut rest = content[end..].chars();
    match rest.next() {
        None => true,
        Some(c) if word(c) || c == '@' => false,
        Some('.' | '-') => {
            let after = rest.find(|c| !matches!(c, '.' | '-'));
            !after.is_some_and(word)
        }
        Some(_) => true,
    }
}

/// Start offsets of `text` in `content` that stand alone as a whole span.
fn span_starts(content: &str, text: &str) -> Vec<usize> {
    content
        .match_indices(text)
        .map(|(at, _)| at)
        .filter(|&at| {
            let glued = content[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '@');
            !glued && span_ends(content, at + text.len())
        })
        .collect()
}

/// Rewrites the picked spans still whole in `content` to their id tokens,
/// as the current client does (`Client/src/lib/text/pickedMentions.ts`). A
/// span edited after the pick (`@alice` to `@alicia`) stays the text it now
/// is, and so does a spelling two picks with different tokens share.
pub fn apply_picked_mentions(content: &str, picks: &[PickedMention]) -> String {
    let mut by_text: Vec<(&str, Option<&str>)> = Vec::new();
    for pick in picks {
        match by_text.iter_mut().find(|(t, _)| *t == pick.text) {
            Some((_, token)) => {
                if *token != Some(pick.token.as_str()) {
                    *token = None;
                }
            }
            None => by_text.push((&pick.text, Some(&pick.token))),
        }
    }
    let mut hits: Vec<(usize, usize, &str)> = Vec::new();
    for (text, token) in by_text {
        let Some(token) = token else { continue };
        if text.is_empty() {
            continue;
        }
        for start in span_starts(content, text) {
            hits.push((start, start + text.len(), token));
        }
    }
    // Longer spans first where two start together ("@Night Owls" over "@Night").
    hits.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let mut out = String::with_capacity(content.len());
    let mut last = 0;
    for (start, end, token) in hits {
        if start < last {
            continue;
        }
        out.push_str(&content[last..start]);
        out.push_str(token);
        last = end;
    }
    out.push_str(&content[last..]);
    out
}

/// The reverse of [`apply_picked_mentions`], for an edit field: `content`
/// with its id tokens shown as `@name`, and the picks that turn the names
/// back. `name_of` answers a token (`<@7>`, `<@&3>`); one it does not know
/// stays as it is. When the names would not turn back into exactly
/// `content` (two members with one name, a name inside another), the text
/// stays as stored.
pub fn readable_mentions(
    content: &str,
    name_of: impl Fn(&str) -> Option<String>,
) -> (String, Vec<PickedMention>) {
    let (out, picks) = named_mentions(content, name_of);
    if apply_picked_mentions(&out, &picks) == content {
        (out, picks)
    } else {
        (content.to_owned(), Vec::new())
    }
}

/// `content` with its id tokens shown as `@name` ([`readable_mentions`]),
/// also where the names would not turn back into it: for text that is only
/// shown.
pub fn named_mentions(
    content: &str,
    name_of: impl Fn(&str) -> Option<String>,
) -> (String, Vec<PickedMention>) {
    let mut out = String::with_capacity(content.len());
    let mut picks: Vec<PickedMention> = Vec::new();
    let mut rest = content;
    while let Some(at) = rest.find("<@") {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let digits = rest[2..].strip_prefix('&').unwrap_or(&rest[2..]);
        let len = digits.bytes().take_while(u8::is_ascii_digit).count();
        let start = rest.len() - digits.len();
        let token = (len > 0 && digits[len..].starts_with('>')).then(|| &rest[..=start + len]);
        match token.and_then(|t| Some((t, name_of(t)?))) {
            Some((token, name)) => {
                let pick = PickedMention {
                    text: format!("@{name}"),
                    token: token.to_owned(),
                };
                out.push_str(&pick.text);
                if !picks.contains(&pick) {
                    picks.push(pick);
                }
                rest = &rest[token.len()..];
            }
            None => {
                out.push_str("<@");
                rest = &rest[2..];
            }
        }
    }
    out.push_str(rest);
    (out, picks)
}
