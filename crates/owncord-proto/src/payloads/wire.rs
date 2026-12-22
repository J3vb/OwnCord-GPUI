//! Decoding rules shared by the payloads: server times in one layout, and
//! lists in which one bad entry does not cost the others.

use serde::de::{DeserializeOwned, Deserializer};
use serde::{Deserialize, de};
use serde_json::value::RawValue;
use std::fmt;
use std::ops::Deref;

/// A server time as RFC 3339.
///
/// The server writes a time as its database holds it: most columns as
/// `YYYY-MM-DD HH:MM:SS` (UTC, no zone; OwnCord `Server/dbtime`), some as
/// RFC 3339. Both reach the rest of the client as RFC 3339, so one parser
/// reads every time and two times of one kind compare as text. Anything else
/// is passed on unchanged.
pub(crate) fn rfc3339(raw: String) -> String {
    let stored = raw.split_at_checked(19).is_some_and(|(secs, rest)| {
        let mut layout = secs.bytes().zip(*b"0000-00-00 00:00:00");
        let fraction = rest.strip_prefix('.');
        layout.all(|(c, p)| match p {
            b'0' => c.is_ascii_digit(),
            p => c == p,
        }) && (rest.is_empty()
            || fraction.is_some_and(|f| !f.is_empty() && f.bytes().all(|c| c.is_ascii_digit())))
    });
    if !stored {
        return raw;
    }
    let mut out = raw;
    out.replace_range(10..11, "T");
    out.push('Z');
    out
}

/// `deserialize_with` for a time kept as a plain string.
pub(crate) fn time<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    String::deserialize(d).map(rfc3339)
}

/// As [`time`], for a time that may be absent or `null`.
pub(crate) fn opt_time<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.map(rfc3339))
}

/// A list the server sends once and does not repeat: an entry this build
/// cannot read is left out and counted, and the rest is used. `null` reads as
/// an empty list; a value that is not a list still fails.
#[derive(Clone, PartialEq, Eq)]
pub struct Entries<T> {
    items: Vec<T>,
    skipped: u32,
    skipped_ids: Vec<i64>,
}

impl<T> Entries<T> {
    /// How many entries could not be read.
    pub fn skipped(&self) -> u32 {
        self.skipped
    }

    /// The `id` of each entry that could not be read and has one: a paged
    /// list still moves its cursor past them.
    pub fn skipped_ids(&self) -> &[i64] {
        &self.skipped_ids
    }
}

impl<T> Default for Entries<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            skipped: 0,
            skipped_ids: Vec::new(),
        }
    }
}

impl<T> From<Vec<T>> for Entries<T> {
    fn from(items: Vec<T>) -> Self {
        Self {
            items,
            ..Self::default()
        }
    }
}

impl<T> FromIterator<T> for Entries<T> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        Vec::from_iter(items).into()
    }
}

impl<T> Deref for Entries<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.items
    }
}

impl<T: fmt::Debug> fmt::Debug for Entries<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entries")
            .field("items", &self.items)
            .field("skipped", &self.skipped)
            .finish()
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Entries<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct List<T>(std::marker::PhantomData<T>);
        impl<'de, T: DeserializeOwned> de::Visitor<'de> for List<T> {
            type Value = Entries<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a list")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Entries<T>, E> {
                Ok(Entries::default())
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Entries<T>, A::Error> {
                let mut out = Entries::default();
                while let Some(raw) = seq.next_element::<Box<RawValue>>()? {
                    match serde_json::from_str(raw.get()) {
                        Ok(item) => out.items.push(item),
                        Err(_) => {
                            out.skipped = out.skipped.saturating_add(1);
                            #[derive(Deserialize)]
                            struct Id {
                                id: i64,
                            }
                            if let Ok(entry) = serde_json::from_str::<Id>(raw.get()) {
                                out.skipped_ids.push(entry.id);
                            }
                        }
                    }
                }
                Ok(out)
            }
        }
        d.deserialize_any(List(std::marker::PhantomData))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_times_become_rfc3339_and_others_stay() {
        let t = |s: &str| rfc3339(s.to_owned());
        assert_eq!(t("2026-12-22 10:26:35"), "2026-12-22T10:26:35Z");
        assert_eq!(t("2026-12-22 10:26:35.250"), "2026-12-22T10:26:35.250Z");
        for kept in [
            "2026-12-22T10:26:35Z",
            "2026-12-22T10:26:35+01:00",
            "2026-12-22 10:26:35+01:00",
            "2026-12-22 10:26",
            "2026-12-22 10:26:35.",
            "2026-12-2é 10:26:35",
            "",
            "t",
        ] {
            assert_eq!(t(kept), kept);
        }
    }

    #[test]
    fn stored_and_rfc3339_times_keep_their_order() {
        let mut v = [
            "2026-12-22T10:26:36Z",
            "2026-12-22 10:26:35",
            "2026-12-22 23:00:00",
            "2026-12-22T11:00:00Z",
        ]
        .map(|s| rfc3339(s.to_owned()));
        v.sort();
        assert_eq!(
            v,
            [
                "2026-12-22T10:26:35Z",
                "2026-12-22T10:26:36Z",
                "2026-12-22T11:00:00Z",
                "2026-12-22T23:00:00Z",
            ]
        );
    }

    #[test]
    fn a_bad_entry_is_skipped_and_counted() {
        let e: Entries<u8> = serde_json::from_str(r#"[1, "x", {"a": [2]}, 300, 4]"#).unwrap();
        assert_eq!((&*e, e.skipped()), (&[1, 4][..], 3));
        let e: Entries<u8> = serde_json::from_str("null").unwrap();
        assert_eq!((e.len(), e.skipped()), (0, 0));
        assert!(serde_json::from_str::<Entries<u8>>(r#"{"a": 1}"#).is_err());
        assert!(serde_json::from_str::<Entries<u8>>("7").is_err());
    }
}
