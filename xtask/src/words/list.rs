//! The list of texts that are not in the current client,
//! `xtask/words/list.toml`.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use anyhow::{Result, bail};
use serde::Deserialize;

const HEADER: &str = "\
# The texts of `app/owncord-ui/src/text/` that the current client does not
# have letter by letter (D-713). `cargo xtask update-lists` takes out what is
# no longer needed. After a merge conflict keep the rows of both sides and run
# it.
#
# kept  the current client has another text for it, and this one stays. A new
#       row needs a decision.
# own   the current client has nothing that says this.
";

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    #[serde(default)]
    kept: Vec<Group>,
    #[serde(default)]
    own: Vec<Group>,
}

/// Keys that are on the list for one reason.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    why: String,
    keys: BTreeSet<String>,
}

fn has(groups: &[Group], key: &str) -> bool {
    groups.iter().any(|group| group.keys.contains(key))
}

impl List {
    pub fn parse(text: &str) -> Result<Self> {
        let list: Self = toml::from_str(text)?;
        let groups = || list.kept.iter().chain(&list.own);
        if groups().any(|group| group.why.trim().is_empty()) {
            bail!("a group of keys without a reason (`why`)");
        }
        let mut seen = BTreeSet::new();
        let keys = groups().flat_map(|group| &group.keys);
        for key in keys {
            if !seen.insert(key) {
                bail!("`{key}` is on the list twice");
            }
        }
        Ok(list)
    }

    pub fn is_kept(&self, key: &str) -> bool {
        has(&self.kept, key)
    }

    pub fn is_own(&self, key: &str) -> bool {
        has(&self.own, key)
    }

    /// Takes out the keys of both kinds of groups for which `needed` is false.
    pub fn retain_groups(&mut self, needed: impl Fn(&String) -> bool) {
        for groups in [&mut self.kept, &mut self.own] {
            for group in &mut *groups {
                group.keys.retain(&needed);
            }
            groups.retain(|group| !group.keys.is_empty());
        }
    }

    pub fn len(&self) -> usize {
        let groups = self.kept.iter().chain(&self.own);
        groups.map(|group| group.keys.len()).sum()
    }

    /// One key per line, sorted, so two changes rarely touch the same one.
    pub fn render(&self) -> String {
        let quoted = |text: &str| toml::Value::from(text).to_string();
        let mut out = HEADER.to_owned();
        for (table, groups) in [("kept", &self.kept), ("own", &self.own)] {
            for group in groups {
                let _ = write!(
                    out,
                    "\n[[{table}]]\nwhy = {}\nkeys = [\n",
                    quoted(&group.why)
                );
                for key in &group.keys {
                    let _ = writeln!(out, "    {},", quoted(key));
                }
                out.push_str("]\n");
            }
        }
        out
    }
}

/// The rows that make `new` looser than `old`: another text that stays as it
/// is.
pub fn looser(old: &List, new: &List) -> Vec<String> {
    let kept = new.kept.iter().flat_map(|group| &group.keys);
    let came = kept.filter(|key| !old.is_kept(key));
    came.map(|key| format!("{key}: now stays different (`kept`)"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "[[kept]]\nwhy = \"C\"\nkeys = [\n    \"C\",\n]\n\n\
        [[own]]\nwhy = \"says \\\"D\\\"\"\nkeys = [\n    \"D\",\n    \"E\",\n]\n";

    #[test]
    fn the_file_reads_back_as_written() {
        let list = List::parse(TEXT).unwrap();
        let text = list.render();
        assert_eq!(List::parse(&text).unwrap(), list);
        assert!(text.contains("    \"D\",\n    \"E\",\n]"), "{text}");
        assert_eq!(list.len(), 3);
    }

    #[test]
    fn a_key_has_one_row_and_a_group_a_reason() {
        for (from, to) in [("\"D\",", "\"C\","), ("\"C\"\nkeys", "\" \"\nkeys")] {
            let text = TEXT.replacen(from, to, 1);
            assert_ne!(text, TEXT);
            assert!(List::parse(&text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_text_that_stays_may_go_but_not_come() {
        let old = List::parse(TEXT).unwrap();
        let count = |from: &str, to: &str| {
            let text = TEXT.replacen(from, to, 1);
            assert_ne!(text, TEXT);
            looser(&old, &List::parse(&text).unwrap()).len()
        };
        assert_eq!(count("    \"C\",", ""), 0);
        assert_eq!(count("    \"C\",", "    \"C\",\n    \"F\","), 1);
        assert_eq!(count("    \"D\",", "    \"D\",\n    \"F\","), 0);
    }
}
