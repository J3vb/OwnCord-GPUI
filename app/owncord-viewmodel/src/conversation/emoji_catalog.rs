//! The Unicode emoji set the reaction picker and the composer's `:` list
//! search (D-28: the `emojis` crate, CLDR order and names), and the emoji
//! the viewer used last.
//!
//! Only emoji up to Unicode [`MAX_UNICODE`] are offered, as in the current
//! client: the colour emoji fonts of Windows and Linux draw newer ones as
//! empty boxes (O-09).

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use crate::conversation::autocomplete::{CatalogEmoji, unicode_rank};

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

/// The skin tone of the emoji that have one (hands, people).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SkinTone {
    /// The yellow of the emoji as they are.
    #[default]
    Default,
    /// Light.
    Light,
    /// Medium light.
    MediumLight,
    /// Medium.
    Medium,
    /// Medium dark.
    MediumDark,
    /// Dark.
    Dark,
}

impl SkinTone {
    /// Every tone, light to dark.
    pub const ALL: [Self; 6] = [
        Self::Default,
        Self::Light,
        Self::MediumLight,
        Self::Medium,
        Self::MediumDark,
        Self::Dark,
    ];

    fn of_crate(self) -> emojis::SkinTone {
        match self {
            Self::Default => emojis::SkinTone::Default,
            Self::Light => emojis::SkinTone::Light,
            Self::MediumLight => emojis::SkinTone::MediumLight,
            Self::Medium => emojis::SkinTone::Medium,
            Self::MediumDark => emojis::SkinTone::MediumDark,
            Self::Dark => emojis::SkinTone::Dark,
        }
    }

    /// `ch` in this tone; `ch` itself when it has no tones.
    #[must_use]
    pub fn apply(self, ch: &'static str) -> &'static str {
        if self == Self::Default {
            return ch;
        }
        emojis::get(ch)
            .and_then(|e| e.with_skin_tone(self.of_crate()))
            .map_or(ch, emojis::Emoji::as_str)
    }

    /// The raised hand that stands for the tone on the picker's button.
    #[must_use]
    pub fn hand(self) -> &'static str {
        self.apply("\u{270B}")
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
    /// Every name, and each name without its underscores where that is not
    /// another emoji's name.
    by_name: HashMap<String, &'static str>,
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
        let mut by_name = HashMap::new();
        let mut loose = Vec::new();
        for e in groups.iter().flat_map(|(_, list)| list) {
            for n in &e.names {
                by_name.entry((*n).to_owned()).or_insert(e.ch);
                if n.contains('_') {
                    loose.push((n.replace('_', ""), e.ch));
                }
            }
        }
        for (n, ch) in loose {
            by_name.entry(n).or_insert(ch);
        }
        Self { groups, by_name }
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

    /// The emoji a typed `:name:` stands for (`thumbsup`, `+1`).
    #[must_use]
    pub fn by_name(&self, name: &str) -> Option<&'static str> {
        self.by_name.get(name).copied()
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

/// The number of characters of the longest emoji, with room to spare.
const LONGEST: usize = 12;

/// How many emoji `text` is made of, spaces aside; `None` when it holds
/// anything else.
#[must_use]
pub fn count_emoji(text: &str) -> Option<usize> {
    let mut rest = text.trim_start();
    let mut n: usize = 0;
    while let Some(first) = rest.chars().next() {
        if first.is_alphabetic() {
            return None;
        }
        // The longest match: a family or a flag starts with an emoji too.
        let len = rest
            .char_indices()
            .take(LONGEST)
            .map(|(i, c)| i.saturating_add(c.len_utf8()))
            .filter(|&end| rest.get(..end).is_some_and(|s| emojis::get(s).is_some()))
            .last()?;
        n = n.saturating_add(1);
        rest = rest.get(len..).unwrap_or_default().trim_start();
    }
    Some(n)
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
    tone: SkinTone,
}

impl RecentEmoji {
    /// An empty list.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The list of an earlier run, newest first, and its skin tone.
    #[must_use]
    pub fn kept(list: &[String], tone: SkinTone) -> Self {
        let list = (list.iter().take(MAX_RECENT))
            .map(|e| Arc::from(e.as_str()))
            .collect();
        Self { list, tone }
    }

    /// The list, newest first.
    #[must_use]
    pub fn list(&self) -> &[Arc<str>] {
        &self.list
    }

    /// The skin tone new picks get.
    #[must_use]
    pub fn tone(&self) -> SkinTone {
        self.tone
    }

    /// Chooses the skin tone. Returns whether it changed.
    pub fn set_tone(&mut self, tone: SkinTone) -> bool {
        let changed = self.tone != tone;
        self.tone = tone;
        changed
    }

    /// Puts `emoji` first, keeping [`MAX_RECENT`].
    pub fn used(&mut self, emoji: &str) {
        self.list.retain(|e| &**e != emoji);
        self.list.insert(0, Arc::from(emoji));
        self.list.truncate(MAX_RECENT);
    }

    /// The `n` quick reactions: the newest picks `usable` here (a server
    /// emoji is not on another server), padded with [`DEFAULT_QUICK`],
    /// never one twice.
    #[must_use]
    pub fn quick(&self, n: usize, usable: impl Fn(&str) -> bool) -> Vec<Arc<str>> {
        let mut out: Vec<Arc<str>> = (self.list.iter())
            .filter(|e| usable(e))
            .take(n)
            .cloned()
            .collect();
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
        assert_eq!(c.by_name("eyes"), Some("\u{1F440}"));
        assert_eq!(c.by_name("+1"), Some("\u{1F44D}"));
        assert_eq!(c.by_name("stuck_out_tongue"), c.by_name("stuckouttongue"));
        assert_eq!(c.by_name("notanemoji"), None);
    }

    #[test]
    fn only_emoji_are_counted() {
        assert_eq!(count_emoji(""), Some(0));
        assert_eq!(count_emoji(" \u{1F602}\u{1F602} \n\u{2764}"), Some(3));
        // A family, a toned thumb, a flag and a keycap are one each.
        let one = [
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
            "\u{1F44D}\u{1F3FD}",
            "\u{1F1E7}\u{1F1EA}",
            "1\u{FE0F}\u{20E3}",
        ];
        for e in one {
            assert_eq!(count_emoji(e), Some(1), "{e}");
        }
        for text in ["12", "\u{1F602}!", "lol \u{1F602}", ":)"] {
            assert_eq!(count_emoji(text), None, "{text}");
        }
    }

    /// Edge case: an emoji without tones, and one of two people, keep a
    /// form the catalog knows.
    #[test]
    fn a_skin_tone_applies_where_there_is_one() {
        assert_eq!(SkinTone::Medium.apply("\u{1F44D}"), "\u{1F44D}\u{1F3FD}");
        assert_eq!(SkinTone::Medium.apply("\u{1F600}"), "\u{1F600}");
        assert_eq!(SkinTone::Default.apply("\u{1F44D}"), "\u{1F44D}");
        assert_eq!(SkinTone::Dark.hand(), "\u{270B}\u{1F3FF}");
        let catalog = EmojiCatalog::get();
        for e in catalog.search("") {
            let toned = SkinTone::Light.apply(e.ch);
            assert_eq!(catalog.find(toned).map(|f| f.ch), Some(e.ch));
        }
    }

    #[test]
    fn recent_emoji_lead_the_quick_reactions() {
        let mut r = RecentEmoji::new();
        assert_eq!(
            r.quick(3, |_| true)
                .iter()
                .map(|e| &**e)
                .collect::<Vec<_>>(),
            DEFAULT_QUICK
        );
        r.used("\u{1F440}");
        r.used("\u{1F44D}");
        r.used("\u{1F440}");
        assert_eq!(
            r.quick(3, |_| true)
                .iter()
                .map(|e| &**e)
                .collect::<Vec<_>>(),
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
