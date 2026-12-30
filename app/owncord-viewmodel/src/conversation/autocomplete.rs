//! Composer autocomplete: which `@`, `#`, `:` or `/` token sits before the
//! caret, and the suggestions for it (UI-30, UI-103). The rules follow the current
//! client's composer (`Client/src/features/messaging/composer`).
//!
//! Pure functions over rows the view model already holds; the composer view
//! draws the list and does the insert.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::{ChannelId, ChannelRow, MemberRow, RoleId, RoleRow, UserId};

use crate::people::rights::{Right, Rights};

mod picked;
mod token;

use token::{MAX_CHANNEL_QUERY, channel_char};

pub use picked::{PickedMention, apply_picked_mentions, named_mentions, readable_mentions};
pub use token::{Token, Trigger, active_token, command_token};

/// Most mention rows; a bare `@` on a typical server lists every member.
pub const MAX_MENTION_SUGGESTIONS: usize = 50;

/// Most channel rows.
pub const MAX_CHANNEL_SUGGESTIONS: usize = 10;

/// Most emoji rows: the list is a shortcut, not the picker.
pub const MAX_EMOJI_SUGGESTIONS: usize = 10;

/// The shortest `:` query that opens the list, so prose ("note: a") stays
/// quiet.
pub const MIN_EMOJI_QUERY: usize = 2;

const EVERYONE: &str = "everyone";

const HERE: &str = "here";

/// One row of the mention list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MentionSuggestion {
    /// `@everyone`.
    Everyone,
    /// `@here`.
    Here,
    /// A member: `token` (the username) is inserted, `label` shown.
    User {
        /// The member.
        id: UserId,
        /// The handle the mention grammar resolves.
        token: Arc<str>,
        /// Display name, else the username.
        label: Arc<str>,
        /// Shown under the label: the top role.
        role: Arc<str>,
    },
    /// A role the viewer may ping.
    Role {
        /// The role.
        id: RoleId,
        /// Its name, inserted and shown.
        name: Arc<str>,
    },
}

impl MentionSuggestion {
    /// The text inserted after the `@`.
    pub fn token(&self) -> &str {
        match self {
            Self::Everyone => EVERYONE,
            Self::Here => HERE,
            Self::User { token, .. } => token,
            Self::Role { name, .. } => name,
        }
    }
}

/// What the mention list is built from.
#[derive(Debug, Clone, Copy)]
pub struct MentionSource<'a> {
    /// The server's members.
    pub members: &'a [crate::people::members::Member],
    /// The server's roles.
    pub roles: &'a [Arc<RoleRow>],
    /// The viewer's role ids.
    pub my_roles: &'a [RoleId],
    /// Authors of the loaded messages of the channel, newest first (repeats
    /// allowed): they are listed first.
    pub recent_authors: &'a [UserId],
    /// The viewer, who keeps an alphabetical place.
    pub me: Option<UserId>,
}

impl MentionSource<'_> {
    /// Whether the viewer holds `right` through any of their roles.
    pub fn may(&self, right: Right) -> bool {
        Rights::of(self.roles, self.my_roles).has(right)
    }
}

fn label_order(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// A matching member: its rank among recent authors, lower-case label and row.
type Candidate<'a> = (Option<usize>, String, &'a MemberRow);

fn by_rank(a: &Candidate<'_>, b: &Candidate<'_>) -> Ordering {
    match (a.0, b.0) {
        (Some(x), Some(y)) if x != y => x.cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        _ => (a.1.cmp(&b.1))
            .then_with(|| a.2.name.cmp(&b.2.name))
            .then_with(|| a.2.id.cmp(&b.2.id)),
    }
}

/// Keeps the first `n` of `v` in `order`, sorted, without sorting the rest.
fn best<T>(v: &mut Vec<T>, n: usize, order: impl Fn(&T, &T) -> Ordering + Copy) {
    if n < v.len() {
        if n > 0 {
            v.select_nth_unstable_by(n - 1, order);
        }
        v.truncate(n);
    }
    v.sort_by(order);
}

/// Whether `query` finds a member or a role, the broadcasts aside.
pub fn mention_matches(query: &str, src: &MentionSource<'_>) -> bool {
    let q = query.to_lowercase();
    let hit = |name: &str| name.to_lowercase().contains(&q);
    let ping_any = src.may(Right::MENTION_EVERYONE);
    (src.members.iter().map(|m| &m.row))
        .any(|m| hit(&m.username) || m.display_name.as_deref().is_some_and(hit))
        || src.roles.iter().any(|r| {
            let lower = r.name.to_lowercase();
            (r.mentionable || ping_any) && lower != EVERYONE && lower != HERE && lower.contains(&q)
        })
}

/// The suggestions for `query`, in list order: `@everyone`/`@here` (only for
/// a viewer allowed to ping them), members matching at the start of their
/// username or display name, then anywhere in it (recent authors first,
/// most recent first, then by name), then roles (prefix before substring).
pub fn mention_suggestions(query: &str, src: &MentionSource<'_>) -> Vec<MentionSuggestion> {
    let q = query.to_lowercase();
    let ping_any = src.may(Right::MENTION_EVERYONE);
    let mut out = Vec::new();
    if ping_any {
        for (s, t) in [
            (MentionSuggestion::Everyone, EVERYONE),
            (MentionSuggestion::Here, HERE),
        ] {
            if t.starts_with(&q) {
                out.push(s);
            }
        }
    }

    let mut ranks: HashMap<UserId, usize> = HashMap::new();
    for a in src.recent_authors {
        if Some(*a) != src.me && !ranks.contains_key(a) {
            ranks.insert(*a, ranks.len());
        }
    }
    let rank = |id: UserId| ranks.get(&id).copied();
    let mut prefix = Vec::new();
    let mut substring = Vec::new();
    for m in src.members.iter().map(|m| &*m.row) {
        let user = m.username.to_lowercase();
        let display = m.display_name.as_deref().unwrap_or("").to_lowercase();
        if !q.is_empty() && !user.contains(&q) && !display.contains(&q) {
            continue;
        }
        let starts = q.is_empty() || user.starts_with(&q) || display.starts_with(&q);
        // `name` is the display name when it says something, else the handle.
        let label = if m.display_name.as_deref() == Some(&*m.name) {
            display
        } else {
            user
        };
        let entry = (rank(m.id), label, m);
        if starts {
            prefix.push(entry);
        } else {
            substring.push(entry);
        }
    }
    let room = MAX_MENTION_SUGGESTIONS - out.len();
    best(&mut prefix, room, by_rank);
    best(&mut substring, room.saturating_sub(prefix.len()), by_rank);
    out.extend(
        prefix
            .into_iter()
            .chain(substring)
            .map(|(_, _, m)| MentionSuggestion::User {
                id: m.id,
                token: Arc::clone(&m.username),
                label: Arc::clone(&m.name),
                role: Arc::clone(&m.top_role),
            }),
    );

    let mut role_prefix = Vec::new();
    let mut role_substring = Vec::new();
    for r in src.roles {
        if !(r.mentionable || ping_any) {
            continue;
        }
        let lower = r.name.to_lowercase();
        // A role named like a broadcast would read as one.
        if lower == EVERYONE || lower == HERE || (!q.is_empty() && !lower.contains(&q)) {
            continue;
        }
        if q.is_empty() || lower.starts_with(&q) {
            role_prefix.push(r);
        } else {
            role_substring.push(r);
        }
    }
    role_prefix.sort_by(|a, b| label_order(&a.name, &b.name));
    role_substring.sort_by(|a, b| label_order(&a.name, &b.name));
    out.extend(
        role_prefix
            .into_iter()
            .chain(role_substring)
            .map(|r| MentionSuggestion::Role {
                id: r.id,
                name: Arc::clone(&r.name),
            }),
    );
    out.truncate(MAX_MENTION_SUGGESTIONS);
    out
}

/// Channels for `query` (the server's; DMs are not channels here): prefix matches before substring matches,
/// each in sidebar order. A name the `#name` grammar cannot express is left
/// out (it would not link), and of channels sharing a name (any case) only
/// the first is offered, as a `#name` link opens it.
pub fn channel_suggestions(query: &str, channels: &[Arc<ChannelRow>]) -> Vec<ChannelId> {
    let q = query.to_lowercase();
    let mut seen: Vec<String> = Vec::new();
    let mut prefix = Vec::new();
    let mut substring = Vec::new();
    for c in channels {
        let lower = c.name.to_lowercase();
        if seen.contains(&lower) {
            continue;
        }
        seen.push(lower.clone());
        let linkable = !c.name.is_empty()
            && c.name.chars().count() <= MAX_CHANNEL_QUERY
            && c.name.chars().all(channel_char);
        if !linkable || (!q.is_empty() && !lower.contains(&q)) {
            continue;
        }
        if q.is_empty() || lower.starts_with(&q) {
            prefix.push(c);
        } else {
            substring.push(c);
        }
    }
    let by_place = |a: &&Arc<ChannelRow>, b: &&Arc<ChannelRow>| {
        a.position.cmp(&b.position).then(a.id.cmp(&b.id))
    };
    prefix.sort_by(by_place);
    substring.sort_by(by_place);
    prefix
        .into_iter()
        .chain(substring)
        .take(MAX_CHANNEL_SUGGESTIONS)
        .map(|c| c.id)
        .collect()
}

/// One Unicode emoji of a catalog.
#[derive(Debug, Clone, Copy)]
pub struct CatalogEmoji<'a> {
    /// The character(s).
    pub ch: &'a str,
    /// Its short names, the first the main one (`thumbs_up`).
    pub names: &'a [&'a str],
    /// Search words, the names included.
    pub keywords: &'a [&'a str],
}

/// One row of the emoji list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmojiSuggestion {
    /// A server emoji: `:shortcode:` is inserted.
    Custom(Arc<str>),
    /// A Unicode emoji: the character is inserted; `name` is shown.
    Unicode {
        /// The character(s).
        ch: Arc<str>,
        /// Its main name.
        name: Arc<str>,
    },
}

impl EmojiSuggestion {
    /// The suggestion in skin tone `tone`.
    #[must_use]
    pub fn toned(mut self, tone: crate::SkinTone) -> Self {
        if let Self::Unicode { ch, .. } = &mut self
            && let Some(e) = crate::EmojiCatalog::get().find(ch)
        {
            *ch = Arc::from(tone.apply(e.ch));
        }
        self
    }
}

/// How well `q` names `e` (lower is better): its main name, another name, a
/// name once underscores drop (`thumbsup`), an exact keyword, a keyword once
/// underscores drop, the start of a keyword, anywhere in one. `None`: no
/// match.
pub(crate) fn unicode_rank(e: &CatalogEmoji<'_>, q: &str) -> Option<u8> {
    let loose = |w: &str| w.replace('_', "") == q;
    let found = e
        .keywords
        .iter()
        .any(|w| w.contains(q) || w.replace('_', "").contains(q));
    if !found {
        return None;
    }
    Some(match e.names.iter().position(|n| *n == q) {
        Some(0) => 0,
        Some(_) => 1,
        None if e.names.iter().any(|n| loose(n)) => 2,
        None if e.keywords.contains(&q) => 3,
        None if e.keywords.iter().any(|w| loose(w)) => 4,
        None if e.keywords.iter().any(|w| w.starts_with(q)) => 5,
        None => 6,
    })
}

/// Emoji for `query` (at least [`MIN_EMOJI_QUERY`] characters): server
/// emoji first (prefix before substring, by name), then Unicode ones by
/// [`unicode_rank`] tier and name.
pub fn emoji_suggestions(
    query: &str,
    custom: &[Arc<str>],
    catalog: &[CatalogEmoji<'_>],
) -> Vec<EmojiSuggestion> {
    let q = query.to_lowercase();
    if q.chars().count() < MIN_EMOJI_QUERY {
        return Vec::new();
    }
    let mut prefix: Vec<&Arc<str>> = Vec::new();
    let mut substring: Vec<&Arc<str>> = Vec::new();
    for code in custom {
        if code.starts_with(&q) {
            prefix.push(code);
        } else if code.contains(&q) {
            substring.push(code);
        }
    }
    prefix.sort();
    substring.sort();
    let mut out: Vec<EmojiSuggestion> = prefix
        .into_iter()
        .chain(substring)
        .map(|c| EmojiSuggestion::Custom(Arc::clone(c)))
        .collect();
    if out.len() < MAX_EMOJI_SUGGESTIONS {
        let mut ranked: Vec<(u8, &str, &str)> = catalog
            .iter()
            .filter_map(|e| {
                let name = e.names.first().copied().unwrap_or("");
                unicode_rank(e, &q).map(|r| (r, name, e.ch))
            })
            .collect();
        ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        out.extend(
            ranked
                .into_iter()
                .map(|(_, name, ch)| EmojiSuggestion::Unicode {
                    ch: Arc::from(ch),
                    name: Arc::from(name),
                }),
        );
    }
    out.truncate(MAX_EMOJI_SUGGESTIONS);
    out
}

pub mod nobody;
#[cfg(test)]
mod tests;
