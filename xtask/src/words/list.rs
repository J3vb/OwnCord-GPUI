//! The list of texts that are not in the current client,
//! `xtask/words/list.toml`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use anyhow::{Result, bail};
use serde::Deserialize;

const HEADER: &str = "\
# The texts of `app/owncord-ui/src/text/` that the current client does not
# have letter by letter (D-713). `cargo xtask update-lists` takes out what is
# no longer needed. After a merge conflict keep the rows of both sides and run
# it.
#
# differs  the text has to become that of the current client named here. No new
#          rows.
# kept     the current client has another text for it, and this one stays. A new
#          row needs a decision.
# own      the current client has nothing that says this.
";

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    /// Key, and the name of the text it has to become.
    #[serde(default)]
    pub differs: BTreeMap<String, String>,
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
        for key in keys.chain(list.differs.keys()) {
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
        self.differs.len() + groups.map(|group| group.keys.len()).sum::<usize>()
    }

    /// One key per line, sorted, so two changes rarely touch the same one.
    pub fn render(&self) -> String {
        let quoted = |text: &str| toml::Value::from(text).to_string();
        let mut out = format!("{HEADER}\n[differs]\n");
        for (key, name) in &self.differs {
            let _ = writeln!(out, "{key} = {}", quoted(name));
        }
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

/// The rows that make `new` looser than `old`. A key with a new name takes the
/// place of the old one: it has to become the same text.
pub fn looser(old: &List, new: &List) -> Vec<String> {
    let mut left: Vec<&String> = (old.differs.iter())
        .filter(|(key, _)| !new.differs.contains_key(*key))
        .map(|(_, name)| name)
        .collect();
    let mut out = Vec::new();
    for (key, name) in &new.differs {
        if old.differs.contains_key(key) {
            continue;
        }
        match left.iter().position(|gone| *gone == name) {
            Some(at) => drop(left.swap_remove(at)),
            None => out.push(format!(
                "{key}: another text than `{name}`, not on the list before"
            )),
        }
    }
    let kept = new.kept.iter().flat_map(|group| &group.keys);
    let came = kept.filter(|key| !old.is_kept(key));
    out.extend(came.map(|key| format!("{key}: now stays different (`kept`)")));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "[differs]\nA = \"a.a\"\nB = \"a.b\"\n\n\
        [[kept]]\nwhy = \"C\"\nkeys = [\n    \"C\",\n]\n\n\
        [[own]]\nwhy = \"says \\\"D\\\"\"\nkeys = [\n    \"D\",\n    \"E\",\n]\n";

    #[test]
    fn the_file_reads_back_as_written() {
        let list = List::parse(TEXT).unwrap();
        let text = list.render();
        assert_eq!(List::parse(&text).unwrap(), list);
        assert!(text.contains("\nB = \"a.b\"\n"), "{text}");
        assert!(text.contains("    \"D\",\n    \"E\",\n]"), "{text}");
        assert_eq!(list.len(), 5);
    }

    #[test]
    fn a_key_has_one_row_and_a_group_a_reason() {
        for (from, to) in [("\"D\",", "\"A\","), ("\"C\"\nkeys", "\" \"\nkeys")] {
            let text = TEXT.replacen(from, to, 1);
            assert_ne!(text, TEXT);
            assert!(List::parse(&text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_difference_may_go_or_get_a_new_name_but_not_come() {
        let old = List::parse(TEXT).unwrap();
        let count = |from: &str, to: &str| {
            let text = TEXT.replacen(from, to, 1);
            assert_ne!(text, TEXT);
            looser(&old, &List::parse(&text).unwrap()).len()
        };
        assert_eq!(count("A = \"a.a\"\n", ""), 0);
        assert_eq!(count("A = \"a.a\"\n", "Z = \"a.a\"\n"), 0);
        assert_eq!(count("A = \"a.a\"\n", "Z = \"a.z\"\n"), 1);
        assert_eq!(count("A = \"a.a\"\n", "A = \"a.a\"\nZ = \"a.a\"\n"), 1);
        assert_eq!(count("    \"C\",", "    \"C\",\n    \"F\","), 1);
        assert_eq!(count("    \"D\",", "    \"D\",\n    \"F\","), 0);
    }
}
