//! A file name fit to pre-fill a save dialog, from a name a server sent.
//!
//! Ported from J3vb/OwnCord `Client/src/lib/text/fileName.ts` (AGPL-3.0):
//! the part after the last `/` or `\`, without control or format characters
//! (format covers the bidi overrides and isolates, which can make a name
//! show a different extension); leading and trailing dots and spaces go (no
//! hidden or dot-only names), the characters Windows refuses in a name
//! become `_`, and a long name is cut keeping its extension. The length is
//! counted in characters here, not UTF-16 units.

use std::sync::LazyLock;

use regex::Regex;

/// The longest name kept, in characters.
pub const MAX_FILE_NAME_CHARS: usize = 180;
/// The name used when nothing of the given one is left.
pub const FALLBACK_FILE_NAME: &str = "file";
/// The longest name kept, in UTF-8 bytes: common file systems take 255.
pub const MAX_FILE_NAME_BYTES: usize = 240;
/// The longest tail kept as an extension when a long name is cut.
const MAX_EXTENSION_CHARS: usize = 16;

#[allow(clippy::expect_used, reason = "a constant pattern")]
static DROPPED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{Cc}\p{Cf}]").expect("valid pattern"));

fn cut(text: &str, chars: usize) -> &str {
    text.char_indices()
        .nth(chars)
        .map_or(text, |(i, _)| &text[..i])
}

fn trim_dots_and_spaces(s: &str) -> &str {
    s.trim_matches(|c: char| c == '.' || c.is_whitespace())
}

fn cut_bytes(text: &str, bytes: usize) -> &str {
    text.get(..text.floor_char_boundary(bytes)).unwrap_or(text)
}

fn cap_length(name: &str) -> String {
    if name.chars().count() <= MAX_FILE_NAME_CHARS && name.len() <= MAX_FILE_NAME_BYTES {
        return name.to_owned();
    }
    let split = name
        .rfind('.')
        .filter(|&dot| dot > 0)
        .map(|dot| name.split_at(dot))
        .filter(|(_, ext)| ext.chars().count() <= MAX_EXTENSION_CHARS);
    match split {
        Some((stem, ext)) => {
            let room = MAX_FILE_NAME_CHARS.saturating_sub(ext.chars().count());
            let stem = cut(stem, room);
            let stem = cut_bytes(stem, MAX_FILE_NAME_BYTES.saturating_sub(ext.len()));
            format!("{stem}{ext}")
        }
        None => cut_bytes(cut(name, MAX_FILE_NAME_CHARS), MAX_FILE_NAME_BYTES).to_owned(),
    }
}

/// Whether Windows would open a device for `name` instead of a file: its
/// part before the first dot is `CON`, `PRN`, `AUX`, `NUL`, or `COM` or
/// `LPT` with one digit, in any case.
fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let stem = stem.to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|n| {
                let mut digits = n.chars();
                matches!(digits.next(), Some('0'..='9' | '¹' | '²' | '³'))
                    && digits.next().is_none()
            })
}

/// `name` made safe to suggest in a save dialog; [`FALLBACK_FILE_NAME`]
/// when nothing is left.
#[must_use]
pub fn clean_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let dropped = DROPPED.replace_all(base, "");
    let replaced: String = dropped
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut safe = trim_dots_and_spaces(&replaced).to_owned();
    if is_device_name(&safe) {
        safe.insert(0, '_');
    }
    let capped = cap_length(&safe);
    let capped = trim_dots_and_spaces(&capped);
    if capped.is_empty() {
        FALLBACK_FILE_NAME.to_owned()
    } else {
        capped.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_controls_and_reserved_characters_go() {
        assert_eq!(clean_file_name("notes.pdf"), "notes.pdf");
        assert_eq!(clean_file_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_file_name("C:\\Users\\x\\a.txt"), "a.txt");
        assert_eq!(clean_file_name("a<b>:c?.txt"), "a_b__c_.txt");
        assert_eq!(clean_file_name("evil\u{202e}gpj.exe"), "evilgpj.exe");
        assert_eq!(clean_file_name("tab\there.txt"), "tabhere.txt");
        assert_eq!(clean_file_name("  ..hidden. "), "hidden");
        assert_eq!(clean_file_name("..."), FALLBACK_FILE_NAME);
        assert_eq!(clean_file_name("dir/"), FALLBACK_FILE_NAME);
    }

    #[test]
    fn a_device_name_is_not_suggested() {
        for name in [
            "CON",
            "nul.txt",
            "Com1.tar.gz",
            "lpt¹",
            "aux .log",
            " prn. ",
        ] {
            assert!(clean_file_name(name).starts_with('_'), "{name}");
        }
        for name in ["console.txt", "com.txt", "com10", "nul_.txt", "my.con"] {
            assert_eq!(clean_file_name(name), name);
        }
    }

    #[test]
    fn a_long_name_keeps_its_extension() {
        let long = format!("{}.tar.gz", "e".repeat(300));
        let cleaned = clean_file_name(&long);
        assert_eq!(cleaned.chars().count(), MAX_FILE_NAME_CHARS);
        assert!(cleaned.ends_with(".gz"));
        let wide = format!("{}.pdf", "日".repeat(170));
        let cleaned = clean_file_name(&wide);
        assert!(cleaned.len() <= MAX_FILE_NAME_BYTES, "{}", cleaned.len());
        assert!(cleaned.ends_with(".pdf"));
        let odd = format!("{}.{}", "a".repeat(200), "b".repeat(40));
        assert_eq!(clean_file_name(&odd).chars().count(), MAX_FILE_NAME_CHARS);
    }
}
