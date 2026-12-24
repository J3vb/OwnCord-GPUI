// Modified for OwnCord-GPUI: this file is ours (D-581).

//! Which characters each font has, without loading the fonts.
//!
//! A text with a character that no fallback list has a font for is tried with
//! every font on the computer. Loading them all for that keeps them all in
//! memory, and shapes the text once per font, each time. This reads the
//! character table of every font once and keeps only the ranges.

use alloc::sync::Arc;
use alloc::vec::Vec;

use icu_normalizer::properties::{
    CanonicalCombiningClassMapBorrowed, CanonicalCompositionBorrowed,
    CanonicalDecompositionBorrowed, Decomposed,
};
use skrifa::raw::{
    tables::cmap::{CmapIterLimits, CmapSubtable},
    TableProvider as _,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::HashMap;

type Ranges = Arc<[(u32, u32)]>;

#[derive(Debug)]
pub(super) struct Coverage {
    faces: HashMap<fontdb::ID, Ranges>,
}

impl Coverage {
    pub(super) fn read(db: &fontdb::Database) -> Self {
        // The faces of a family mostly have the same characters.
        let mut seen: HashMap<Ranges, ()> = HashMap::default();
        let mut faces = HashMap::default();
        for face in db.faces() {
            let ranges = db
                .with_face_data(face.id, |data, index| {
                    ranges_of_font(&skrifa::FontRef::from_index(data, index).ok()?)
                })
                .flatten()
                .unwrap_or_default();
            let ranges = match seen.get_key_value(ranges.as_slice()) {
                Some((known, ())) => Arc::clone(known),
                None => {
                    let ranges: Ranges = ranges.into();
                    seen.insert(Arc::clone(&ranges), ());
                    ranges
                }
            };
            faces.insert(face.id, ranges);
        }
        Self { faces }
    }

    pub(super) fn covers_any(&self, id: fontdb::ID, clusters: &[&str]) -> bool {
        self.faces
            .get(&id)
            .is_some_and(|ranges| clusters.iter().any(|cluster| covers(ranges, cluster)))
    }
}

/// Reads the same table as the shaper does.
fn ranges_of_font(font: &skrifa::FontRef) -> Option<Vec<(u32, u32)>> {
    let (_, _, table) = font.cmap().ok()?.best_subtable()?;
    Some(match table {
        CmapSubtable::Format0(old) => {
            ranges_of((0..=0xFF).filter(|c| old.map_codepoint(*c).is_some()))
        }
        table => ranges_of(
            table
                .iter_with_limits(CmapIterLimits::default_for_font(font))
                .filter(|(_, glyph)| glyph.to_u32() != 0)
                .map(|(c, _)| c),
        ),
    })
}

fn ranges_of(characters: impl Iterator<Item = u32>) -> Vec<(u32, u32)> {
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    let mut sorted = true;
    for c in characters {
        match ranges.last_mut() {
            Some((_, last)) if c == *last + 1 => *last = c,
            Some((_, last)) if c <= *last => {
                sorted = false;
                ranges.push((c, c));
            }
            _ => ranges.push((c, c)),
        }
    }
    if !sorted {
        ranges.sort_unstable();
        ranges.dedup_by(|next, kept| {
            let joined = next.0 <= kept.1.saturating_add(1);
            if joined {
                kept.1 = kept.1.max(next.1);
            }
            joined
        });
    }
    ranges
}

/// The most characters of a cluster that are looked at. A real one has a few.
const MAX_CLUSTER: usize = 32;

/// The different clusters that `texts` begin with. The shaper names a text once
/// for each glyph it has no picture for, so the same one often comes many times.
pub(super) fn first_clusters<'a>(texts: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut seen: HashMap<&str, ()> = HashMap::default();
    let mut last = None;
    let mut clusters = Vec::new();
    for text in texts {
        if last.replace(text.len()) == Some(text.len()) {
            continue;
        }
        let cluster = first_cluster(text);
        if seen.insert(cluster, ()).is_none() {
            clusters.push(cluster);
        }
    }
    clusters
}

/// The first cluster of a text as the shaper sees it: a mark belongs to what is
/// before it, also after a character that takes no marks. Of a very long one,
/// the first part.
fn first_cluster(text: &str) -> &str {
    let text = match text.char_indices().nth(MAX_CLUSTER) {
        Some((end, _)) => &text[..end],
        None => text,
    };
    let is_mark = |c: char| CanonicalCombiningClassMapBorrowed::new().get_u8(c) != 0;
    let end = text
        .grapheme_indices(true)
        .skip(1)
        .find(|(_, next)| !next.starts_with(is_mark))
        .map_or(text.len(), |(at, _)| at);
    &text[..end]
}

/// Whether a font can draw the cluster the way the shaper goes about it: a
/// character that the font does not have is taken apart, and a mark is joined
/// to what is before it. This may say yes too often, which costs one try with
/// that font. A wrong no would draw a box.
fn covers(ranges: &[(u32, u32)], cluster: &str) -> bool {
    let mut shown = cluster.chars().filter(|c| !is_ignorable(*c)).peekable();
    if shown.peek().is_none() {
        return cluster.chars().all(|c| has(ranges, c));
    }
    // What the marks are joined to, and whether all up to here can be drawn.
    let mut base = None;
    let mut drawn = true;
    for c in shown {
        let joined = base.and_then(|base| CanonicalCompositionBorrowed::new().compose(base, c));
        if let Some(joined) = joined {
            drawn = has(ranges, joined) || drawn && has_or_parts(ranges, c);
            base = Some(joined);
            continue;
        }
        if CanonicalCombiningClassMapBorrowed::new().get_u8(c) == 0 {
            if !drawn {
                return false;
            }
            base = Some(c);
            drawn = has_or_parts(ranges, c);
        } else if !has_or_parts(ranges, c) {
            return false;
        }
    }
    drawn
}

/// Whether the font has the character, all the characters it is made of, or the
/// plain hyphen or space the shaper takes for it.
fn has_or_parts(ranges: &[(u32, u32)], c: char) -> bool {
    let instead = match c {
        '\u{2011}' => Some('\u{2010}'),
        '\u{A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => Some(' '),
        _ => None,
    };
    if has(ranges, c) || instead.is_some_and(|c| has(ranges, c)) {
        return true;
    }
    match CanonicalDecompositionBorrowed::new().decompose(c) {
        Decomposed::Default => false,
        Decomposed::Singleton(same) => has_or_parts(ranges, same),
        Decomposed::Expansion(first, mark) => has(ranges, mark) && has_or_parts(ranges, first),
    }
}

fn has(ranges: &[(u32, u32)], c: char) -> bool {
    let c = u32::from(c);
    let after = ranges.partition_point(|(first, _)| *first <= c);
    after > 0 && ranges[after - 1].1 >= c
}

/// Characters the shaper mostly leaves out when the font does not have them.
fn is_ignorable(c: char) -> bool {
    matches!(u32::from(c),
        0xAD | 0x34F | 0x61C | 0x17B4..=0x17B5 | 0x180B..=0x180F
        | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F
        | 0xFE00..=0xFE0F | 0xFEFF | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A
        | 0xFFF0..=0xFFF8 | 0xE0000..=0xE0FFF)
}

#[cfg(test)]
mod tests {
    use super::{covers, first_cluster, first_clusters, ranges_of, MAX_CLUSTER};

    #[test]
    fn neighbours_become_one_range_in_any_order() {
        assert_eq!(
            ranges_of([1, 2, 3, 7, 9, 10].into_iter()),
            [(1, 3), (7, 7), (9, 10)]
        );
        assert_eq!(
            ranges_of([9, 1, 3, 2, 10, 1].into_iter()),
            [(1, 3), (9, 10)]
        );
        assert_eq!(ranges_of([].into_iter()), []);
    }

    #[test]
    fn a_cluster_needs_all_its_characters_but_the_ignorable_ones() {
        let ranges = [(0x61, 0x7A), (0x301, 0x301)];
        assert!(covers(&ranges, "a"));
        assert!(covers(&ranges, "e\u{301}"));
        assert!(covers(&ranges, "e\u{FE0F}"));
        assert!(!covers(&ranges, "e\u{302}"));
        assert!(!covers(&ranges, "\u{60}"));
        assert!(!covers(&ranges, "\u{7B}"));
        assert!(!covers(&ranges, "\u{200D}"));
        assert!(covers(&[(0x200D, 0x200D)], "\u{200D}"));
    }

    #[test]
    fn a_character_is_covered_by_the_ones_it_is_made_of() {
        for (cluster, parts) in [
            ("\u{FA33}", &[0x52C9][..]),
            ("\u{2329}", &[0x3008]),
            ("\u{2011}", &[0x2010]),
            ("\u{2003}\u{301}", &[0x20, 0x301]),
            ("\u{30F7}", &[0x3099, 0x30EF]),
            ("\u{6C0}", &[0x654, 0x6D5]),
            ("\u{AC01}", &[0x11A8, 0xAC00]),
            ("\u{AC01}", &[0x1100, 0x1161, 0x11A8]),
            ("\u{1EC7}", &[0x65, 0x302, 0x323]),
        ] {
            let font = |has: &[u32]| {
                let mut has = has.to_vec();
                has.sort_unstable();
                ranges_of(has.into_iter())
            };
            assert!(covers(&font(parts), cluster), "{cluster:?}");
            for i in 0..parts.len() {
                let mut fewer = parts.to_vec();
                fewer.remove(i);
                assert!(!covers(&font(&fewer), cluster), "{cluster:?} without {i}");
            }
        }
    }

    #[test]
    fn marks_belong_to_the_cluster_before_them() {
        assert_eq!(first_cluster("ab"), "a");
        assert_eq!(first_cluster("a\u{301}\u{302}b"), "a\u{301}\u{302}");
        assert_eq!(first_cluster("\u{1D178}\u{301}b"), "\u{1D178}\u{301}");
        assert_eq!(first_cluster("\u{1D178}\u{1D178}"), "\u{1D178}");
        assert_eq!(first_cluster(""), "");
    }

    #[test]
    fn a_cluster_is_looked_at_once_and_only_its_first_part() {
        let pile = format!("\u{378}{}", "\u{302E}".repeat(3_999));
        let clusters = first_clusters((0..4_000).map(|_| pile.as_str()));
        assert_eq!(clusters.len(), 1);
        assert_eq!(clusters[0].chars().count(), MAX_CLUSTER);

        let same = "\u{378}".repeat(4_000);
        let starts = same.char_indices().map(|(at, _)| &same[at..]);
        assert_eq!(first_clusters(starts), ["\u{378}"]);

        let text = "\u{378}\u{379}b\u{378}";
        let starts = text.char_indices().map(|(at, _)| &text[at..]);
        assert_eq!(first_clusters(starts), ["\u{378}", "\u{379}", "b"]);
    }

    #[test]
    fn a_mark_is_covered_by_the_character_it_makes() {
        assert!(covers(&[(0xE2, 0xE2)], "a\u{302}"));
        assert!(covers(&[(0x304C, 0x304C)], "\u{304B}\u{3099}"));
        assert!(!covers(&[(0x61, 0x61)], "a\u{302}"));
        assert!(!covers(&[(0x302, 0x302)], "a\u{302}"));

        // The mark below stays, the one above is joined to the letter.
        assert!(covers(&[(0xE2, 0xE2), (0x331, 0x331)], "a\u{331}\u{302}"));

        let syllables = [(0xAC00, 0xD7A3)];
        assert!(covers(&syllables, "\u{1112}\u{1161}\u{11AB}"));
        assert!(covers(&syllables, "\u{1100}\u{1161}"));
        assert!(!covers(&syllables, "\u{1100}"));
        assert!(covers(&[(0x1100, 0x11FF)], "\u{1112}\u{1161}\u{11AB}"));
    }
}
