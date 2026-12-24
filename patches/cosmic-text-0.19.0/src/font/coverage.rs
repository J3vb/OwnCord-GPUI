// Modified for OwnCord-GPUI: this file is ours (D-581).

//! Which characters each font has, without loading the fonts.
//!
//! A text with a character that no fallback list has a font for is tried with
//! every font on the computer. Loading them all for that keeps them all in
//! memory, and shapes the text once per font, each time. This reads the
//! character table of every font once and keeps only the ranges.

use alloc::sync::Arc;
use alloc::vec::Vec;

use skrifa::MetadataProvider;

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
                    let font = skrifa::FontRef::from_index(data, index).ok()?;
                    Some(ranges_of(font.charmap().mappings().map(|(c, _)| c)))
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

fn covers(ranges: &[(u32, u32)], cluster: &str) -> bool {
    if let Some(syllable) = hangul_syllable(cluster) {
        if has(ranges, syllable) {
            return true;
        }
    }
    let mut shown = cluster.chars().filter(|c| !is_ignorable(*c)).peekable();
    if shown.peek().is_none() {
        return cluster.chars().all(|c| has(ranges, u32::from(c)));
    }
    shown.all(|c| {
        let c = u32::from(c);
        has(ranges, c) || is_ideograph_twin(c) && has(ranges, 0x4E00)
    })
}

fn has(ranges: &[(u32, u32)], c: u32) -> bool {
    let after = ranges.partition_point(|(first, _)| *first <= c);
    after > 0 && ranges[after - 1].1 >= c
}

/// Ideographs that stand for another one. The shaper takes that one when the
/// font does not have the twin.
fn is_ideograph_twin(c: u32) -> bool {
    matches!(c, 0xF900..=0xFAFF | 0x2F800..=0x2FA1F)
}

/// Characters the shaper mostly leaves out when the font does not have them.
fn is_ignorable(c: char) -> bool {
    matches!(u32::from(c),
        0xAD | 0x34F | 0x61C | 0x17B4..=0x17B5 | 0x180B..=0x180F
        | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F
        | 0xFE00..=0xFE0F | 0xFEFF | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A
        | 0xE0000..=0xE0FFF)
}

/// The syllable that separate Hangul letters make up. The shaper puts them
/// together, and many fonts have only the syllables.
fn hangul_syllable(cluster: &str) -> Option<u32> {
    let mut letters = cluster.chars().map(u32::from);
    let lead = letters.next().filter(|c| (0x1100..=0x1112).contains(c))? - 0x1100;
    let vowel = letters.next().filter(|c| (0x1161..=0x1175).contains(c))? - 0x1161;
    let tail = match letters.next() {
        None => 0,
        Some(c) if (0x11A8..=0x11C2).contains(&c) => c - 0x11A7,
        Some(_) => return None,
    };
    letters
        .next()
        .is_none()
        .then_some(0xAC00 + (lead * 21 + vowel) * 28 + tail)
}

#[cfg(test)]
mod tests {
    use super::{covers, ranges_of};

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
    fn a_twin_ideograph_is_covered_by_a_font_with_ideographs() {
        assert!(covers(&[(0x4E00, 0x9FFF)], "\u{FA33}"));
        assert!(!covers(&[(0x61, 0x7A)], "\u{FA33}"));
    }

    #[test]
    fn separate_hangul_letters_are_covered_by_their_syllable() {
        let syllables = [(0xAC00, 0xD7A3)];
        assert!(covers(&syllables, "\u{1112}\u{1161}\u{11AB}"));
        assert!(covers(&syllables, "\u{1100}\u{1161}"));
        assert!(!covers(&syllables, "\u{1100}"));
        assert!(covers(&[(0x1100, 0x11FF)], "\u{1112}\u{1161}\u{11AB}"));
    }
}
