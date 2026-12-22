//! The Unicode emoji set the reaction picker and the composer's `:` list
//! search (D-28: the `emojis` crate, CLDR order and names), and the emoji
//! the viewer used last.
//!
//! Only emoji up to Unicode [`MAX_UNICODE`] are offered, as in the current
//! client: the colour emoji fonts of Windows and Linux draw newer ones as
//! empty boxes (O-09).

use std::sync::{Arc, OnceLock};

use crate::autocomplete::{CatalogEmoji, unicode_rank};

/// The most emoji a message may hold and still be drawn large (the current
/// client's `MAX_JUMBO_EMOJI`).
const MAX_LARGE: usize = 27;
/// Bytes of the longest emoji (a family with skin tones), rounded up.
const MAX_EMOJI_BYTES: usize = 48;

/// Whether `text` is nothing but a few emoji, which are then drawn large.
#[must_use]
pub fn only_emoji(text: &str) -> bool {
    let mut rest = text.trim();
    let mut count = 0;
    while !rest.is_empty() {
        if count == MAX_LARGE {
            return false;
        }
        // The longest one first: a family begins with a person.
        let Some(len) = rest
            .char_indices()
            .map(|(at, c)| at + c.len_utf8())
            .take_while(|end| *end <= MAX_EMOJI_BYTES)
            .filter(|end| rest.get(..*end).is_some_and(|e| emojis::get(e).is_some()))
            .last()
        else {
            return false;
        };
        count += 1;
        rest = rest.get(len..).unwrap_or_default().trim_start();
    }
    count > 0
}

/// The newest Unicode version whose emoji are offered.
pub const MAX_UNICODE: (u32, u32) = (15, 1);

/// The picker's Unicode categories, in CLDR order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EmojiGroup {
    /// Smileys and emotion.
    Smileys,
    /// People and body.
    People,
    /// Animals and nature.
    Nature,
    /// Food and drink.
    Food,
    /// Travel and places.
    Travel,
    /// Activities.
    Activities,
    /// Objects.
    Objects,
    /// Symbols.
    Symbols,
    /// Flags.
    Flags,
}

impl EmojiGroup {
    fn of(g: emojis::Group) -> Self {
        match g {
            emojis::Group::SmileysAndEmotion => Self::Smileys,
            emojis::Group::PeopleAndBody => Self::People,
            emojis::Group::AnimalsAndNature => Self::Nature,
            emojis::Group::FoodAndDrink => Self::Food,
            emojis::Group::TravelAndPlaces => Self::Travel,
            emojis::Group::Activities => Self::Activities,
            emojis::Group::Objects => Self::Objects,
            emojis::Group::Symbols => Self::Symbols,
            emojis::Group::Flags => Self::Flags,
        }
    }
}

/// One emoji of the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    /// The character(s), fully qualified.
    pub ch: &'static str,
    /// Its short names, the first the one shown (`:thumbsup:`); the CLDR
    /// name with underscores when it has none.
    pub names: Vec<&'static str>,
    /// Search words: the CLDR name's words, then the short names.
    pub keywords: Vec<&'static str>,
}

impl CatalogEntry {
    /// The name shown for it, without colons.
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.names.first().copied().unwrap_or(self.ch)
    }

    fn as_ranked(&self) -> CatalogEmoji<'_> {
        CatalogEmoji {
            ch: self.ch,
            names: &self.names,
            keywords: &self.keywords,
        }
    }
}

/// The Unicode emoji, by group.
#[derive(Debug)]
pub struct EmojiCatalog {
    groups: Vec<(EmojiGroup, Vec<CatalogEntry>)>,
}

impl EmojiCatalog {
    /// The catalog, built on first use.
    pub fn get() -> &'static Self {
        static CATALOG: OnceLock<EmojiCatalog> = OnceLock::new();
        CATALOG.get_or_init(Self::build)
    }

    fn build() -> Self {
        let max = emojis::UnicodeVersion::new(MAX_UNICODE.0, MAX_UNICODE.1);
        let mut groups: Vec<(EmojiGroup, Vec<CatalogEntry>)> = Vec::new();
        for e in emojis::iter().filter(|e| e.unicode_version() <= max) {
            let group = EmojiGroup::of(e.group());
            if groups.last().is_none_or(|(g, _)| *g != group) {
                groups.push((group, Vec::new()));
            }
            if let Some((_, list)) = groups.last_mut() {
                list.push(entry(e));
            }
        }
        Self { groups }
    }

    /// The groups in picker order, each with its emoji.
    pub fn groups(&self) -> impl Iterator<Item = (EmojiGroup, &[CatalogEntry])> {
        self.groups.iter().map(|(g, list)| (*g, list.as_slice()))
    }

    /// Every emoji as the composer's `:` list ranks them.
    #[must_use]
    pub fn ranked(&self) -> Vec<CatalogEmoji<'_>> {
        self.entries().map(CatalogEntry::as_ranked).collect()
    }

    /// The emoji `query` names, best first (the `:` list's ranking, then
    /// catalog order); every emoji for an empty query.
    #[must_use]
    pub fn search(&self, query: &str) -> Vec<&CatalogEntry> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return self.entries().collect();
        }
        let mut hits: Vec<(u8, usize, &CatalogEntry)> = self
            .entries()
            .enumerate()
            .filter_map(|(n, e)| {
                let rank = if e.ch == q {
                    Some(0)
                } else {
                    unicode_rank(&e.as_ranked(), &q)
                };
                rank.map(|r| (r, n, e))
            })
            .collect();
        hits.sort_by_key(|(r, n, _)| (*r, *n));
        hits.into_iter().map(|(_, _, e)| e).collect()
    }

    /// The catalog entry of `ch`, toned or not, qualified or not.
    #[must_use]
    pub fn find(&self, ch: &str) -> Option<&CatalogEntry> {
        let base = emojis::get(ch)?;
        let base = base
            .with_skin_tone(emojis::SkinTone::Default)
            .unwrap_or(base);
        self.entries().find(|e| e.ch == base.as_str())
    }

    fn entries(&self) -> impl Iterator<Item = &CatalogEntry> {
        self.groups.iter().flat_map(|(_, list)| list.iter())
    }
}

fn entry(e: &'static emojis::Emoji) -> CatalogEntry {
    let mut names: Vec<&'static str> = e.shortcodes().collect();
    if names.is_empty() {
        names.push(e.name());
    }
    let mut keywords: Vec<&'static str> = e
        .name()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    keywords.extend(names.iter().copied());
    CatalogEntry {
        ch: e.as_str(),
        names,
        keywords,
    }
}

/// How many emoji the recent list keeps.
pub const MAX_RECENT: usize = 20;

/// The fixed picks that pad the quick reactions while fewer recent emoji
/// exist (the current client's `quickReactions.ts`).
pub const DEFAULT_QUICK: [&str; 3] = ["\u{1F44D}", "\u{2764}\u{FE0F}", "\u{1F602}"];

/// The emoji the viewer picked last, newest first, for this run of the app.
#[derive(Debug, Default)]
pub struct RecentEmoji {
    list: Vec<Arc<str>>,
}

impl RecentEmoji {
    /// An empty list.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The list, newest first.
    #[must_use]
    pub fn list(&self) -> &[Arc<str>] {
        &self.list
    }

    /// Puts `emoji` first, keeping [`MAX_RECENT`].
    pub fn used(&mut self, emoji: &str) {
        self.list.retain(|e| &**e != emoji);
        self.list.insert(0, Arc::from(emoji));
        self.list.truncate(MAX_RECENT);
    }

    /// The `n` quick reactions: the newest picks, padded with
    /// [`DEFAULT_QUICK`], never one twice.
    #[must_use]
    pub fn quick(&self, n: usize) -> Vec<Arc<str>> {
        let mut out: Vec<Arc<str>> = self.list.iter().take(n).cloned().collect();
        for d in DEFAULT_QUICK {
            if out.len() >= n {
                break;
            }
            if !out.iter().any(|e| &**e == d) {
                out.push(Arc::from(d));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_few_emoji_and_nothing_else_are_drawn_large() {
        for yes in [
            "\u{1f600}",
            " \u{1f44d}\u{1f3fd} \u{1f602}\n",
            "\u{2764}\u{fe0f}",
            "\u{2764}",
            "\u{1f1e7}\u{1f1ea}",
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
            "1\u{fe0f}\u{20e3}",
        ] {
            assert!(only_emoji(yes), "{yes:?}");
        }
        for no in ["", "  ", "hi \u{1f600}", "\u{1f600}!", "1", "#", ":smile:"] {
            assert!(!only_emoji(no), "{no:?}");
        }
        assert!(only_emoji(&"\u{1f600}".repeat(MAX_LARGE)));
        assert!(!only_emoji(&"\u{1f600}".repeat(MAX_LARGE + 1)));
    }

    #[test]
    fn the_catalog_has_every_group_in_order_and_stops_at_its_unicode_version() {
        let c = EmojiCatalog::get();
        let groups: Vec<EmojiGroup> = c.groups().map(|(g, _)| g).collect();
        assert_eq!(
            groups,
            [
                EmojiGroup::Smileys,
                EmojiGroup::People,
                EmojiGroup::Nature,
                EmojiGroup::Food,
                EmojiGroup::Travel,
                EmojiGroup::Activities,
                EmojiGroup::Objects,
                EmojiGroup::Symbols,
                EmojiGroup::Flags,
            ]
        );
        let first = c.groups().next().unwrap().1;
        assert_eq!(first[0].ch, "\u{1F600}");
        // Unicode 16 (face with bags under eyes) is left out.
        assert!(c.find("\u{1FAE9}").is_none());
        assert!(c.groups().all(|(_, l)| l.len() > 10));
    }

    #[test]
    fn search_ranks_a_name_before_a_word_and_finds_toned_and_bare_forms() {
        let c = EmojiCatalog::get();
        let hits = c.search("eyes");
        assert_eq!(hits[0].ch, "\u{1F440}", "the emoji named eyes comes first");
        assert!(hits.len() > 1, "other emoji with the word too");
        assert!(c.search("zzqqx").is_empty());
        assert_eq!(c.search("").len(), c.ranked().len());
        // A toned thumbs up and an unqualified heart find their entries.
        assert_eq!(c.find("\u{1F44D}\u{1F3FD}").unwrap().ch, "\u{1F44D}");
        assert_eq!(c.find("\u{2764}").unwrap().ch, "\u{2764}\u{FE0F}");
        assert_eq!(c.find("\u{1F440}").unwrap().name(), "eyes");
    }

    #[test]
    fn recent_emoji_lead_the_quick_reactions() {
        let mut r = RecentEmoji::new();
        assert_eq!(
            r.quick(3).iter().map(|e| &**e).collect::<Vec<_>>(),
            DEFAULT_QUICK
        );
        r.used("\u{1F440}");
        r.used("\u{1F44D}");
        r.used("\u{1F440}");
        assert_eq!(
            r.quick(3).iter().map(|e| &**e).collect::<Vec<_>>(),
            ["\u{1F440}", "\u{1F44D}", "\u{2764}\u{FE0F}"],
            "newest first, padded, no repeats"
        );
        for n in 0..30 {
            r.used(&format!(":e{n}:"));
        }
        assert_eq!(r.list().len(), MAX_RECENT);
        assert_eq!(&*r.list()[0], ":e29:");
    }
}
