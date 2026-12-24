//! The list of what is over a limit, `xtask/limits.toml`.

use std::collections::BTreeMap;
use std::fmt;
use std::fmt::Write as _;

use anyhow::{Result, anyhow, bail};

use super::{Kind, Over};

const HEADER: &str = "\
# What is over the limits of `cargo xtask check-limits`, each with a ceiling
# of its own. The list only shrinks: split a file or function that grows.
# Written by `cargo xtask update-lists`, which never raises a number. After a
# merge conflict keep either side and run it.
";

/// A file, or one number of a function: its crate and name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    kind: Kind,
    place: String,
    name: String,
}

impl Key {
    pub fn new(kind: Kind, place: &str, name: &str) -> Self {
        Self {
            kind,
            place: place.to_owned(),
            name: name.to_owned(),
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            Kind::File | Kind::TestFile => write!(f, "{} (lines)", self.place),
            Kind::Lines => write!(f, "{} {} (lines)", self.place, self.name),
            Kind::Branches => write!(f, "{} {} (branches)", self.place, self.name),
            Kind::Depth => write!(f, "{} {} (levels deep)", self.place, self.name),
        }
    }
}

/// The tables of the file and what they hold.
const TABLES: &[(&str, Kind)] = &[
    ("files", Kind::File),
    ("test-files", Kind::TestFile),
    ("function-lines", Kind::Lines),
    ("function-branches", Kind::Branches),
    ("function-depth", Kind::Depth),
];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct List(BTreeMap<Key, usize>);

impl List {
    /// The list for what is over a limit now.
    pub fn of(over: &BTreeMap<Key, Over>) -> Self {
        Self(
            over.iter()
                .map(|(key, o)| (key.clone(), key.kind.ceiling(o.size)))
                .collect(),
        )
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn parse(text: &str) -> Result<Self> {
        let root: toml::Table = toml::from_str(text)?;
        let mut out = BTreeMap::new();
        for (table, rows) in &root {
            let Some((_, kind)) = TABLES.iter().find(|(name, _)| name == table) else {
                bail!("unknown table `{table}`");
            };
            let rows = rows
                .as_table()
                .ok_or_else(|| anyhow!("`{table}` is not a table"))?;
            for (row, ceiling) in rows {
                let (place, name) = row.split_once(' ').unwrap_or((row, ""));
                let ceiling = ceiling
                    .as_integer()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| anyhow!("`{row}`: the ceiling is not a number"))?;
                out.insert(Key::new(*kind, place, name), ceiling);
            }
        }
        Ok(Self(out))
    }

    /// One row per line, sorted, so two changes rarely touch the same one.
    pub fn render(&self) -> String {
        let mut out = HEADER.to_owned();
        for (table, kind) in TABLES {
            let _ = write!(out, "\n[{table}]\n");
            for (key, ceiling) in self.0.iter().filter(|(k, _)| k.kind == *kind) {
                let gap = if key.name.is_empty() { "" } else { " " };
                let _ = writeln!(out, "\"{}{gap}{}\" = {ceiling}", key.place, key.name);
            }
        }
        out
    }
}

/// What the tree breaks, given the list.
pub fn problems(over: &BTreeMap<Key, Over>, list: &List) -> Vec<String> {
    over.iter()
        .filter_map(|(key, Over { size, file })| {
            let ceiling = list.0.get(key).copied();
            let ceiling = ceiling.unwrap_or_else(|| key.kind.limit());
            (*size > ceiling)
                .then(|| format!("{file}: {key}: {size}, at most {ceiling}. Split it."))
        })
        .collect()
}

/// The rows of files and functions that are no longer over a limit, or no
/// longer there.
pub fn gone(over: &BTreeMap<Key, Over>, list: &List) -> Vec<String> {
    let rows = list.0.keys().filter(|key| !over.contains_key(key));
    rows.map(Key::to_string).collect()
}

/// How many rows allow more than the tree needs.
pub fn spare(over: &BTreeMap<Key, Over>, list: &List) -> usize {
    let needed = List::of(over);
    list.0
        .iter()
        .filter(|(key, ceiling)| needed.0.get(key).is_none_or(|now| now < ceiling))
        .count()
}

/// The rows that make `new` looser than `old`. A row that is on both may not
/// rise. A new row, for a file that moved or half of one that was split, may
/// not cost more than what came off the list in the same change. Only rows of
/// a place it `touched` pay: what earlier work made shorter is not its to spend.
pub fn looser(old: &List, new: &List, touched: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = new
        .0
        .iter()
        .filter_map(|(key, now)| {
            let before = old.0.get(key)?;
            (now > before).then(|| format!("{key}: {now}, was {before}"))
        })
        .collect();
    for (_, kind) in TABLES {
        let excess = |list: &List| -> usize {
            list.0
                .iter()
                .filter(|(k, _)| k.kind == *kind && touched(&k.place))
                .map(|(k, ceiling)| ceiling.saturating_sub(k.kind.limit()))
                .sum()
        };
        let (before, now) = (excess(old), excess(new));
        if now <= before {
            continue;
        }
        out.extend(
            new.0
                .iter()
                .filter(|(k, _)| k.kind == *kind && !old.0.contains_key(k))
                .map(|(key, now)| format!("{key}: {now}, not on the list before")),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over(rows: &[(&str, usize)]) -> BTreeMap<Key, Over> {
        rows.iter()
            .map(|(file, size)| {
                let over = Over {
                    size: *size,
                    file: (*file).to_owned(),
                };
                (Key::new(Kind::File, file, ""), over)
            })
            .collect()
    }

    fn list(rows: &[(&str, usize)]) -> List {
        List(
            rows.iter()
                .map(|(file, n)| (Key::new(Kind::File, file, ""), *n))
                .collect(),
        )
    }

    #[test]
    fn the_file_reads_back_as_written() {
        let mut all = over(&[("a.rs", 501), ("b/c.rs", 730)]);
        all.insert(
            Key::new(Kind::Branches, "crates/a", "T::f"),
            Over {
                size: 21,
                file: "crates/a/src/lib.rs".to_owned(),
            },
        );
        let list = List::of(&all);
        let text = list.render();
        assert!(
            text.contains("\"a.rs\" = 550\n\"b/c.rs\" = 750\n"),
            "{text}"
        );
        assert!(text.contains("\"crates/a T::f\" = 25\n"), "{text}");
        assert_eq!(List::parse(&text).unwrap(), list);
        assert!(problems(&all, &list).is_empty());
    }

    #[test]
    fn an_unlisted_file_has_the_limit_and_a_listed_one_its_ceiling() {
        let listed = list(&[("a.rs", 800)]);
        assert_eq!(problems(&over(&[("a.rs", 800)]), &listed).len(), 0);
        assert_eq!(problems(&over(&[("a.rs", 801)]), &listed).len(), 1);
        let two = over(&[("a.rs", 800), ("b.rs", 501)]);
        assert_eq!(problems(&two, &listed).len(), 1);
    }

    // Edge case: code that got shorter or went away never fails on its row,
    // so two changes that both take code out do not meet in the list.
    #[test]
    fn a_row_that_is_too_high_is_only_counted() {
        let listed = list(&[("a.rs", 800), ("b.rs", 900)]);
        for (now, spare_rows) in [
            (over(&[("a.rs", 751), ("b.rs", 900)]), 0),
            (over(&[("a.rs", 750), ("b.rs", 900)]), 1),
            (over(&[]), 2),
        ] {
            assert!(problems(&now, &listed).is_empty());
            assert_eq!(spare(&now, &listed), spare_rows);
        }
    }

    // Edge case: a split or a move makes new rows. They pass when the change
    // took at least as much off the list, and never raise an old row.
    #[test]
    fn a_new_row_is_paid_for_by_the_same_change() {
        let old = list(&[("a.rs", 2000), ("b.rs", 900)]);
        let split = list(&[("a/one.rs", 900), ("a/two.rs", 1100), ("b.rs", 900)]);
        assert!(looser(&old, &split, |_| true).is_empty());
        let grown = list(&[("a.rs", 1000), ("b.rs", 950)]);
        assert_eq!(looser(&old, &grown, |_| true).len(), 1);
        let added = list(&[("a.rs", 2000), ("b.rs", 900), ("c.rs", 550)]);
        assert_eq!(looser(&old, &added, |_| true).len(), 1);
    }

    // Edge case: another change already made `b.rs` shorter and left the row.
    #[test]
    fn a_new_row_is_not_paid_for_by_earlier_work() {
        let old = list(&[("a.rs", 2000), ("b.rs", 900)]);
        let new = list(&[("a.rs", 2000), ("c.rs", 900)]);
        assert!(looser(&old, &new, |_| true).is_empty());
        assert_eq!(looser(&old, &new, |place| place == "c.rs").len(), 1);
    }

    #[test]
    fn an_unknown_table_is_an_error() {
        assert!(List::parse("[file]\n\"a.rs\" = 600\n").is_err());
        assert!(List::parse("[files]\n\"a.rs\" = \"many\"\n").is_err());
    }
}
