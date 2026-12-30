//! Suggestions for the filter typed in the message search field (UI-33):
//! which token sits before the caret, and what can complete it.
//!
//! Pure functions over rows the view model already holds; the search view
//! draws the list and does the insert.

use std::sync::Arc;

use owncord_client::types::{ChannelId, ChannelKind, ChannelRow, UserId};
use owncord_text::search::{FILTER_KEYS, filter_token};

use crate::conversation::autocomplete::{MentionSource, MentionSuggestion, mention_suggestions};
use crate::people::members::Member;

/// Most members or channels listed for a filter.
pub const MAX_FILTER_VALUES: usize = 6;

/// The filter words in the order the list shows them.
const WORDS: [&str; 8] = [
    "from", "in", "has", "mentions", "before", "after", "during", "pinned",
];

/// The kinds `has:` takes (OwnCord `docs/api.md`, "Filters").
const HAS_KINDS: [&str; 5] = ["link", "image", "file", "video", "sound"];

/// The token that ends at the caret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaretToken {
    /// Byte offset of the token's first character.
    pub start: usize,
    /// The filter key, lower case, once its colon is typed.
    pub key: Option<&'static str>,
    /// What is typed of the value, without quotes and a leading `@` or `#`;
    /// without a key, the word itself.
    pub query: String,
}

/// The token before the caret, split as the server splits a query: at white
/// space, except inside a filter's quoted value.
pub fn caret_token(before_caret: &str) -> CaretToken {
    let mut start = 0;
    let mut at = 0;
    while let Some(rest) = before_caret.get(at..) {
        start = at + (rest.len() - rest.trim_start().len());
        let rest = rest.trim_start();
        let quoted = filter_of(rest)
            .and_then(|(_, value)| value.strip_prefix('"'))
            .map(|value| {
                let open = rest.len() - value.len();
                value.find('"').map_or(rest.len(), |close| open + close + 1)
            });
        let end = quoted.or_else(|| rest.find(char::is_whitespace));
        match end {
            Some(end) if end < rest.len() => at = start + end,
            _ => break,
        }
    }
    let token = before_caret.get(start..).unwrap_or("");
    match filter_of(token) {
        Some((key, value)) => {
            let value = value.replace('"', "");
            let value = match key {
                "from" | "mentions" => value.strip_prefix('@').unwrap_or(&value),
                "in" => value.strip_prefix('#').unwrap_or(&value),
                _ => &value,
            };
            CaretToken {
                start,
                key: Some(key),
                query: value.to_owned(),
            }
        }
        None => CaretToken {
            start,
            key: None,
            query: token.to_owned(),
        },
    }
}

/// The filter key `token` starts with, and all that follows its colon.
fn filter_of(token: &str) -> Option<(&'static str, &str)> {
    let (key, value) = token.split_once(':')?;
    let key = FILTER_KEYS.iter().find(|k| k.eq_ignore_ascii_case(key))?;
    Some((key, value))
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterSuggestion {
    /// A member, for `from:` and `mentions:`.
    Member {
        /// The member.
        id: UserId,
        /// The name the filter takes.
        username: Arc<str>,
        /// The name shown.
        label: Arc<str>,
    },
    /// A channel, for `in:`.
    Channel {
        /// The channel.
        id: ChannelId,
        /// Its name.
        name: Arc<str>,
        /// Its type.
        kind: ChannelKind,
    },
    /// A fixed value, for `has:` and `pinned:`.
    Value(&'static str),
    /// A filter word to add.
    Word(&'static str),
}

impl FilterSuggestion {
    /// Whether the row adds a filter word, not a value.
    pub fn is_word(&self) -> bool {
        matches!(self, Self::Word(_))
    }

    /// Whether the value being typed before the caret is this row's, in full.
    pub fn is_typed(&self, before_caret: &str) -> bool {
        let value = match self {
            Self::Member { username, .. } => username,
            Self::Channel { name, .. } => &**name,
            Self::Value(v) => *v,
            Self::Word(_) => return false,
        };
        caret_token(before_caret).query.to_lowercase() == value.to_lowercase()
    }

    /// Where the row's text goes and what it is: it replaces the query from
    /// the returned byte offset up to the caret.
    pub fn completion(&self, before_caret: &str) -> (usize, String) {
        let token = caret_token(before_caret);
        let value = match self {
            Self::Member { username, .. } => username,
            Self::Channel { name, .. } => &**name,
            Self::Value(v) => *v,
            Self::Word(w) => {
                let typed = token.key.is_none() && starts_word(w, &token.query);
                return if typed {
                    (token.start, format!("{w}:"))
                } else {
                    let gap = if before_caret.ends_with(char::is_whitespace) {
                        ""
                    } else {
                        " "
                    };
                    (before_caret.len(), format!("{gap}{w}:"))
                };
            }
        };
        let key = token.key.unwrap_or_default();
        (token.start, format!("{} ", filter_token(key, value)))
    }
}

/// Whether `typed` (any case) starts the filter word `word`; nothing typed
/// starts them all.
fn starts_word(word: &str, typed: &str) -> bool {
    word.get(..typed.len())
        .is_some_and(|w| w.eq_ignore_ascii_case(typed))
}

/// Whether the caret is inside a filter's quoted value.
fn in_open_quote(before_caret: &str) -> bool {
    before_caret
        .get(caret_token(before_caret).start..)
        .and_then(filter_of)
        .and_then(|(_, value)| value.strip_prefix('"'))
        .is_some_and(|value| !value.contains('"'))
}

/// The rows for the text before the caret: values for the filter being
/// typed, then the filter words (only those the typed word starts, if any).
/// Inside an open quote there are no words: one put there would become part
/// of the value.
pub fn filter_suggestions(
    before_caret: &str,
    members: &[Member],
    channels: &[Arc<ChannelRow>],
) -> Vec<FilterSuggestion> {
    let token = caret_token(before_caret);
    let query = token.query.to_lowercase();
    let mut out: Vec<FilterSuggestion> = match token.key {
        Some("from" | "mentions") => members_matching(&query, members),
        Some("in") => channels_matching(&query, channels),
        Some("has") => fixed(&HAS_KINDS, &query),
        Some("pinned") => fixed(&["true", "false"], &query),
        _ => Vec::new(),
    };
    if in_open_quote(before_caret) {
        return out;
    }
    let started = token.key.is_none() && WORDS.iter().any(|w| starts_word(w, &token.query));
    out.extend(
        WORDS
            .iter()
            .filter(|w| Some(**w) != token.key)
            .filter(|w| !started || starts_word(w, &token.query))
            .map(|w| FilterSuggestion::Word(w)),
    );
    out
}

fn members_matching(query: &str, members: &[Member]) -> Vec<FilterSuggestion> {
    let src = MentionSource {
        members,
        roles: &[],
        my_roles: &[],
        recent_authors: &[],
        me: None,
    };
    mention_suggestions(query, &src)
        .into_iter()
        .filter_map(|s| match s {
            MentionSuggestion::User {
                id, token, label, ..
            } => Some(FilterSuggestion::Member {
                id,
                username: token,
                label,
            }),
            _ => None,
        })
        .take(MAX_FILTER_VALUES)
        .collect()
}

/// Channels whose name holds `query`, those starting with it first, each in
/// the order given. A name shared by several channels is listed once, since
/// `in:` searches all of them.
fn channels_matching(query: &str, channels: &[Arc<ChannelRow>]) -> Vec<FilterSuggestion> {
    let mut seen: Vec<String> = Vec::new();
    let mut found: Vec<(bool, &Arc<ChannelRow>)> = Vec::new();
    for c in channels {
        let name = c.name.to_lowercase();
        if name.contains(query) && !seen.contains(&name) {
            found.push((!name.starts_with(query), c));
            seen.push(name);
        }
    }
    found.sort_by_key(|(later, _)| *later);
    found
        .into_iter()
        .take(MAX_FILTER_VALUES)
        .map(|(_, c)| FilterSuggestion::Channel {
            id: c.id,
            name: Arc::clone(&c.name),
            kind: c.kind,
        })
        .collect()
}

fn fixed(values: &[&'static str], query: &str) -> Vec<FilterSuggestion> {
    values
        .iter()
        .filter(|v| v.starts_with(query))
        .map(|v| FilterSuggestion::Value(v))
        .collect()
}

#[cfg(test)]
mod tests {
    use owncord_client::types::{MemberRow, PresenceRow, UserStatus};
    use proptest::prelude::*;

    use super::*;

    fn member(id: i64, username: &str, name: &str) -> Member {
        let row = MemberRow::new(UserId::new(id).unwrap(), username).with_display_name(Some(name));
        let offline = PresenceRow::new(UserStatus::Offline);
        Member::new(&Arc::new(row), Arc::new(offline))
    }

    fn rows(before: &str) -> Vec<FilterSuggestion> {
        let members = [
            member(1, "jonas", "Jonas Verhaar"),
            member(2, "ann lee", "Ann"),
        ];
        filter_suggestions(before, &members, &[])
    }

    /// The query after picking the first row at the end of `before`.
    fn completed(before: &str) -> String {
        let (at, with) = rows(before)[0].completion(before);
        format!("{}{with}", before.split_at(at).0)
    }

    fn words(before: &str) -> Vec<&'static str> {
        rows(before)
            .iter()
            .filter_map(|s| match s {
                FilterSuggestion::Word(w) => Some(*w),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_token_splits_like_the_server() {
        let t = |s: &str| {
            let t = caret_token(s);
            (t.start, t.key, t.query)
        };
        assert_eq!(t(""), (0, None, String::new()));
        assert_eq!(t("lobby from:jo"), (6, Some("from"), "jo".into()));
        assert_eq!(t("FROM:@jo"), (0, Some("from"), "jo".into()));
        assert_eq!(t("in:#gen"), (0, Some("in"), "gen".into()));
        assert_eq!(t("from:jo "), (8, None, String::new()));
        assert_eq!(t("12:30"), (0, None, "12:30".into()));
        assert_eq!(t(r#"from:"ann l"#), (0, Some("from"), "ann l".into()));
        assert_eq!(t(r#"from:"ann lee" in:g"#), (15, Some("in"), "g".into()));
        assert_eq!(t(r#"from:"ann lee""#), (0, Some("from"), "ann lee".into()));
    }

    #[test]
    fn a_pick_completes_the_filter_typed() {
        assert_eq!(completed("lobby from:jo"), "lobby from:jonas ");
        assert_eq!(completed("from:verh"), "from:jonas ", "display name too");
        assert_eq!(completed(r#"mentions:"ann l"#), r#"mentions:"ann lee" "#);
        assert_eq!(completed("has:im"), "has:image ");
        assert_eq!(completed("pinned:"), "pinned:true ");
    }

    #[test]
    fn a_value_is_typed_once_it_is_whole() {
        let typed = |before: &str| rows(before).iter().any(|r| r.is_typed(before));
        assert!(!typed("from:jo"));
        assert!(typed("from:@Jonas"));
        assert!(typed(r#"from:"ann lee""#));
        assert!(!typed("pinned:"));
        assert!(!typed("jonas"), "a word is no value");
    }

    #[test]
    fn a_word_replaces_its_start_and_follows_anything_else() {
        assert_eq!(completed("lobby fr"), "lobby from:");
        assert_eq!(completed("lobby "), "lobby from:");
        assert_eq!(completed("lobby"), "lobby from:");
        assert_eq!(completed("before:2026-01-02"), "before:2026-01-02 from:");
        assert_eq!(words("p"), ["pinned"]);
        assert!(!words("from:jo").contains(&"from"), "not the one typed");
        assert_eq!(words("zz").len(), WORDS.len());
    }

    #[test]
    fn an_open_quote_offers_no_words() {
        // A word added here would be read as part of the member's name.
        assert_eq!(words(r#"from:"ann l"#), Vec::<&str>::new());
        assert_eq!(words(r#"from:"ann lee""#).len(), WORDS.len() - 1);
        assert_eq!(words(r#"lobby "ann l"#).len(), WORDS.len());
    }

    #[test]
    fn channels_list_each_name_once_prefix_first() {
        let named = |id: i64, name: &str| {
            Arc::new(ChannelRow {
                id: ChannelId::new(id).unwrap(),
                name: name.into(),
                kind: ChannelKind::Text,
                category_id: None,
                category: None,
                category_position: 0,
                position: id,
                topic: None,
                can_send: None,
                can_attach: None,
                can_delete_others: None,
                can_pin: None,
                can_bypass_slow_mode: None,
                slow_mode: 0,
                text_chat: None,
                can_react: None,
                nsfw: false,
                nsfw_acknowledged: false,
                private: false,
                notification_default: owncord_client::types::NotificationLevel::Unset,
                voice: owncord_client::types::VoiceRules::default(),
                forum: None,
            })
        };
        let channels = [
            named(1, "off-games"),
            named(2, "games"),
            named(3, "Games"),
            named(4, "general"),
        ];
        let got: Vec<i64> = filter_suggestions("in:#GAM", &[], &channels)
            .iter()
            .filter_map(|s| match s {
                FilterSuggestion::Channel { id, .. } => Some(id.get()),
                _ => None,
            })
            .collect();
        assert_eq!(got, [2, 1]);
    }

    proptest! {
        #[test]
        fn a_completion_lands_on_a_char_boundary(before in "\\PC{0,24}") {
            for s in rows(&before) {
                let (at, _) = s.completion(&before);
                prop_assert!(before.get(..at).is_some());
            }
        }
    }
}
