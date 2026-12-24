//! `compare-lists` for the files that switch a check off or hold a budget: a
//! pull request may tighten them, and needs the label `raise-baseline` to
//! loosen them (D-552). `limits` looks after its own list.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use serde_json::Value;

use crate::source;
use crate::workspace::Workspace;

/// What makes a place in a file looser.
#[derive(Clone, Copy, Debug)]
enum Loose {
    /// A new entry: an exception, a crate that may come twice.
    Added,
    /// An entry less, or one that says something else: a ban.
    Removed,
    /// A list in the table with a new entry: what a crate may use.
    Widened,
    /// Another value: a switch.
    Changed,
    /// A lint that is gone, at a lower level, or new and off.
    Lowered,
    /// A number that went up, or is gone: a budget.
    Raised,
}

/// File, place in it (keys with dots, empty for all of it), what is looser.
const RULES: &[(&str, &str, Loose)] = &[
    ("budgets.json", "", Loose::Raised),
    ("deny.toml", "graph.targets", Loose::Removed),
    ("deny.toml", "graph.exclude", Loose::Added),
    ("deny.toml", "advisories.ignore", Loose::Added),
    ("deny.toml", "advisories.unsound", Loose::Changed),
    (
        "deny.toml",
        "advisories.unused-ignored-advisory",
        Loose::Changed,
    ),
    ("deny.toml", "advisories.unmaintained", Loose::Changed),
    ("deny.toml", "advisories.yanked", Loose::Changed),
    ("deny.toml", "licenses.allow", Loose::Added),
    ("deny.toml", "licenses.exceptions", Loose::Added),
    ("deny.toml", "licenses.confidence-threshold", Loose::Changed),
    ("deny.toml", "bans.deny", Loose::Removed),
    ("deny.toml", "bans.skip", Loose::Added),
    ("deny.toml", "bans.skip-tree", Loose::Added),
    ("deny.toml", "bans.features", Loose::Removed),
    ("deny.toml", "bans.multiple-versions", Loose::Changed),
    ("deny.toml", "bans.wildcards", Loose::Changed),
    ("deny.toml", "sources.unknown-registry", Loose::Changed),
    ("deny.toml", "sources.unknown-git", Loose::Changed),
    ("deny.toml", "sources.allow-registry", Loose::Added),
    ("deny.toml", "sources.allow-git", Loose::Added),
    (".gitleaks.toml", "extend", Loose::Changed),
    (".gitleaks.toml", "allowlists", Loose::Added),
    (".gitleaksignore", "", Loose::Changed),
    (".github/zizmor.yml", "", Loose::Changed),
    ("Cargo.toml", "workspace.lints.rust", Loose::Lowered),
    ("Cargo.toml", "workspace.lints.clippy", Loose::Lowered),
    ("clippy.toml", "", Loose::Added),
    ("clippy.toml", "disallowed-methods", Loose::Removed),
    ("app/clippy.toml", "disallowed-methods", Loose::Removed),
    // `ci` takes what it does not say itself from `default`.
    (".config/nextest.toml", "profile.default", Loose::Changed),
    (".config/nextest.toml", "profile.ci", Loose::Changed),
    ("xtask/layers.toml", "layers", Loose::Widened),
];

/// The places that are looser than at `revision`.
pub fn compare(ws: &Workspace, revision: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for (file, place, loose) in RULES {
        // A file that is not there has nothing in it.
        let old = match source::at_revision(ws, revision, file)? {
            Some(text) => {
                parse(file, &text).with_context(|| format!("parsing {file} at {revision}"))?
            }
            None => Value::Null,
        };
        let new = match std::fs::read_to_string(ws.path(file)) {
            Ok(text) => parse(file, &text).with_context(|| format!("parsing {file}"))?,
            Err(_) => Value::Null,
        };
        let found = looser(at(&old, place), at(&new, place), *loose);
        out.extend(found.into_iter().map(|what| format!("{file}: {what}")));
    }
    Ok(out)
}

/// TOML and JSON as one kind of value; anything else as its text.
fn parse(file: &str, text: &str) -> Result<Value> {
    Ok(match file.rsplit_once('.') {
        Some((_, "toml")) => serde_json::to_value(toml::from_str::<toml::Table>(text)?)?,
        Some((_, "json")) => serde_json::from_str(text)?,
        _ => Value::from(text),
    })
}

fn at<'a>(root: &'a Value, place: &str) -> &'a Value {
    place
        .split('.')
        .filter(|key| !key.is_empty())
        .fold(root, |value, key| value.get(key).unwrap_or(&Value::Null))
}

fn looser(old: &Value, new: &Value, loose: Loose) -> Vec<String> {
    let (before, now) = (entries(old), entries(new));
    let only = |a: &BTreeMap<String, &Value>, b: &BTreeMap<String, &Value>, what: &str| {
        a.keys()
            .filter(|name| !b.contains_key(*name))
            .map(|name| format!("{what} `{name}`"))
            .collect()
    };
    match loose {
        Loose::Added => only(&now, &before, "new"),
        Loose::Removed => {
            let mut found: Vec<String> = only(&before, &now, "gone:");
            let other = |name: &String, ban: &Value| {
                now.get(name)
                    .is_some_and(|new| meaning(new) != meaning(ban))
            };
            let changed = before.iter().filter(|(name, ban)| other(name, ban));
            found.extend(changed.map(|(name, _)| format!("changed: `{name}`")));
            found
        }
        // A crate that is new itself is in the table for the first time.
        Loose::Widened => before
            .iter()
            .filter_map(|(name, list)| Some((name, entries(list), entries(now.get(name)?))))
            .flat_map(|(name, list, new)| {
                let known = |used: &String| before.contains_key(used) || !now.contains_key(used);
                let added = new
                    .into_keys()
                    .filter(|used| !list.contains_key(used) && known(used));
                let added: Vec<String> = added.collect();
                added
                    .into_iter()
                    .map(move |used| format!("{name}: new `{used}`"))
            })
            .collect(),
        // A whole file.
        Loose::Changed if old != new && [old, new].iter().any(|v| is_text(v)) => {
            vec!["changed".to_owned()]
        }
        Loose::Changed if old != new => vec![format!("{new}, was {old}")],
        Loose::Changed => Vec::new(),
        Loose::Lowered => {
            let lower = |(name, level): &(&String, &&Value)| {
                now.get(*name).map_or(0, |l| rank(l)) < rank(level)
            };
            let off = |(name, level): &(&String, &&Value)| {
                !before.contains_key(*name) && rank(level) == 0
            };
            let lower = before.iter().filter(lower);
            let off = now.iter().filter(off);
            lower
                .map(|(name, _)| format!("lint `{name}` is lower or gone"))
                .chain(off.map(|(name, _)| format!("lint `{name}` is switched off")))
                .collect()
        }
        Loose::Raised => before
            .iter()
            .flat_map(|(name, budget)| {
                let new = now.get(name).copied().unwrap_or(&Value::Null);
                if budget.is_object() {
                    looser(budget, new, loose)
                        .into_iter()
                        .map(|what| format!("{name} {what}"))
                        .collect()
                } else if new.as_f64().is_none_or(|n| Some(n) > budget.as_f64()) {
                    vec![format!("{name}: {new}, was {budget}")]
                } else {
                    Vec::new()
                }
            })
            .collect(),
    }
}

/// Whether `value` is more than a word: a file that is read as it is.
fn is_text(value: &Value) -> bool {
    value.as_str().is_some_and(|text| text.contains('\n'))
}

/// An entry without the words that explain it.
fn meaning(entry: &Value) -> Value {
    let mut entry = entry.clone();
    if let Value::Object(table) = &mut entry {
        table.retain(|key, _| key != "reason");
    }
    entry
}

/// The entries of a table by key, of a list by what they are about: the first
/// of these keys an entry has, or all of it.
fn entries(value: &Value) -> BTreeMap<String, &Value> {
    const NAMES: &[&str] = &["id", "crate", "name", "path"];
    match value {
        Value::Object(table) => table.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Value::Array(list) => list
            .iter()
            .map(|entry| {
                let name = NAMES.iter().find_map(|key| entry.get(key));
                let name = name.unwrap_or(entry);
                let name = name
                    .as_str()
                    .map_or_else(|| name.to_string(), str::to_owned);
                (name, entry)
            })
            .collect(),
        _ => BTreeMap::new(),
    }
}

/// How strict a lint level is; a table holds it under `level`.
fn rank(lint: &Value) -> u8 {
    match lint.get("level").unwrap_or(lint).as_str() {
        Some("forbid") => 3,
        Some("deny") => 2,
        Some("warn") => 1,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn count(old: Value, new: Value, loose: Loose) -> usize {
        looser(&old, &new, loose).len()
    }

    #[test]
    fn an_exception_may_go_but_not_come() {
        let one = json!([{ "id": "RUSTSEC-1", "reason": "a" }]);
        let reworded = json!([{ "id": "RUSTSEC-1", "reason": "b" }]);
        let two = json!([{ "id": "RUSTSEC-1" }, "RUSTSEC-2"]);
        assert_eq!(count(one.clone(), reworded, Loose::Added), 0);
        assert_eq!(count(one.clone(), two.clone(), Loose::Added), 1);
        assert_eq!(count(two.clone(), one.clone(), Loose::Added), 0);
        assert_eq!(count(two, one, Loose::Removed), 1);
        assert_eq!(count(Value::Null, json!(["MIT"]), Loose::Added), 1);
    }

    #[test]
    fn a_lint_may_rise_but_not_fall() {
        let lints = |level: &str| json!({ "a": level, "b": { "level": "deny", "priority": -1 } });
        assert_eq!(count(lints("warn"), lints("forbid"), Loose::Lowered), 0);
        assert_eq!(count(lints("deny"), lints("warn"), Loose::Lowered), 1);
        assert_eq!(count(lints("deny"), json!({}), Loose::Lowered), 2);
        assert_eq!(count(json!({}), lints("allow"), Loose::Lowered), 1);
    }

    #[test]
    fn a_ban_may_be_reworded_but_not_emptied() {
        let ban = |deny: &str, why: &str| json!([{ "crate": "a", "deny": [deny], "reason": why }]);
        assert_eq!(count(ban("x", "1"), ban("x", "2"), Loose::Removed), 0);
        assert_eq!(count(ban("x", "1"), ban("y", "1"), Loose::Removed), 1);
    }

    #[test]
    fn a_new_crate_may_use_others_and_an_old_one_no_more_than_before() {
        let old = json!({ "a": ["b"] });
        let new = |a: Value| json!({ "a": a, "c": ["a", "b"] });
        assert_eq!(count(old.clone(), new(json!([])), Loose::Widened), 0);
        assert_eq!(
            count(old.clone(), new(json!(["b", "c"])), Loose::Widened),
            0
        );
        assert_eq!(count(old, new(json!(["b", "d"])), Loose::Widened), 1);
    }

    // Edge case: a budget that is taken out allows more than one that rises.
    #[test]
    fn a_budget_may_fall_but_not_rise_or_go() {
        let budgets = |n: u32| json!({ "installers": { "x64": n }, "idle": 0 });
        assert_eq!(count(budgets(5), budgets(4), Loose::Raised), 0);
        assert_eq!(count(budgets(5), budgets(6), Loose::Raised), 1);
        assert_eq!(count(budgets(5), json!({ "idle": 1 }), Loose::Raised), 2);
    }

    // Edge case: a file or a place that is gone has no bans, switches or
    // lints left.
    #[test]
    fn a_missing_place_is_looser() {
        let file = json!({ "bans": { "deny": [{ "crate": "ring" }], "wildcards": "deny" } });
        let gone = |place| at(&Value::Null, place).clone();
        assert_eq!(
            count(
                at(&file, "bans.deny").clone(),
                gone("bans.deny"),
                Loose::Removed
            ),
            1
        );
        assert_eq!(
            count(
                at(&file, "bans.wildcards").clone(),
                gone("bans.wildcards"),
                Loose::Changed
            ),
            1
        );
    }

    #[test]
    fn every_rule_names_a_place_that_exists() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        for (file, place, loose) in RULES {
            // There may be no exceptions yet.
            if matches!(loose, Loose::Added) || *file == ".gitleaksignore" {
                continue;
            }
            let text = std::fs::read_to_string(root.join(file)).unwrap();
            let value = parse(file, &text).unwrap();
            assert!(!at(&value, place).is_null(), "{file} has no `{place}`");
        }
    }
}
