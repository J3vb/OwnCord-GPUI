//! `check-rules`: the rules for ast-grep in `rules/checks` name files that
//! exist. A rule with a path of a file that moved checks nothing there, or
//! goes on excusing a new file that takes the old name.
//!
//! `compare` finds what makes a rule looser (D-552).

use std::collections::BTreeSet;

use anyhow::{Context, Result};
use globset::Glob;

use crate::source;
use crate::workspace::Workspace;

const FOLDER: &str = "rules/checks/";

/// What this check reads of a rule. Its file is YAML; both lists are written
/// as `["a", "b"]` or with one `- a` a line.
#[derive(Debug, Default, PartialEq, Eq)]
struct Rule {
    severity: String,
    files: BTreeSet<String>,
    ignores: BTreeSet<String>,
}

fn parse(text: &str) -> Rule {
    let mut rule = Rule::default();
    let mut key = "";
    for line in text.lines() {
        let entries = if let Some(entry) = line.trim_start().strip_prefix("- ") {
            entry
        } else if let Some((name, value)) = line.split_once(':')
            && !line.starts_with([' ', '#'])
        {
            key = name;
            value.trim().trim_matches(['[', ']'])
        } else {
            continue;
        };
        let entries = entries.split(',').map(|e| e.trim().trim_matches('"'));
        let entries = entries.filter(|e| !e.is_empty()).map(str::to_owned);
        match key {
            "severity" => rule.severity = entries.collect(),
            "files" => rule.files.extend(entries),
            "ignores" => rule.ignores.extend(entries),
            _ => {}
        }
    }
    rule
}

/// The paths of a rule that no file has. One that starts with `**` is about a
/// kind of file, and there may be none.
fn dead<'a>(rule: &'a Rule, tracked: &[String]) -> Result<Vec<&'a str>> {
    let mut out = Vec::new();
    let paths = rule.files.iter().chain(&rule.ignores);
    for path in paths.filter(|path| !path.starts_with("**")) {
        let glob = Glob::new(path).with_context(|| format!("`{path}`"))?;
        let glob = glob.compile_matcher();
        if !tracked.iter().any(|rel| glob.is_match(rel)) {
            out.push(path.as_str());
        }
    }
    Ok(out)
}

/// What makes `new` looser than `old`. A file that moved takes the place of
/// one that left; a pattern (`app/**`) never does, as it can hold any number.
fn looser(old: &Rule, new: &Rule) -> Vec<String> {
    let mut out = Vec::new();
    if new.severity != old.severity {
        out.push(format!("severity {}, was {}", new.severity, old.severity));
    }
    let unpaid = |came: &BTreeSet<String>, left: &BTreeSet<String>, what: &str| {
        let is_file = |path: &&String| !path.contains('*');
        let room = left.difference(came).filter(is_file).count();
        let mut more: Vec<_> = came.difference(left).collect();
        if more.len() <= room && more.iter().all(is_file) {
            more.clear();
        }
        let more = more.into_iter();
        more.map(|path| format!("{what} `{path}`"))
            .collect::<Vec<_>>()
    };
    out.extend(unpaid(&new.ignores, &old.ignores, "now leaves out"));
    out.extend(unpaid(&old.files, &new.files, "no longer looks at"));
    out
}

pub fn run(ws: &Workspace) -> Result<Vec<String>> {
    let tracked = source::tracked(ws)?;
    let mut problems = Vec::new();
    for rel in tracked.iter().filter(|rel| rel.starts_with(FOLDER)) {
        let rule = parse(&std::fs::read_to_string(ws.path(rel))?);
        let dead = dead(&rule, &tracked).with_context(|| rel.clone())?;
        problems.extend(
            dead.into_iter()
                .map(|path| format!("{rel}: no file is `{path}`; name it as it is now")),
        );
    }
    Ok(problems)
}

/// The rules that are looser than at `revision`.
pub fn compare(ws: &Workspace, revision: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for (rel, text) in source::folder_at_revision(ws, revision, FOLDER)? {
        let Ok(new) = std::fs::read_to_string(ws.path(&rel)) else {
            out.push(format!("{rel}: the rule is gone"));
            continue;
        };
        let found = looser(&parse(&text), &parse(&new));
        out.extend(found.into_iter().map(|what| format!("{rel}: {what}")));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULE: &str = "id: a\nseverity: error\nmessage: files: no, really\n\
        files: [\"app/**\", \"crates/**\"]\nignores:\n  - \"**/tests.rs\"\n  # why\n  - app/a/b.rs\n\
        rule:\n  any:\n    - pattern: x\n";

    #[test]
    fn a_path_without_a_file_is_reported() {
        let tracked = ["app/a/c.rs", "crates/x/src/lib.rs"].map(str::to_owned);
        let rule = parse(RULE);
        assert_eq!(rule.severity, "error");
        assert_eq!(dead(&rule, &tracked).unwrap(), ["app/a/b.rs"]);
    }

    #[test]
    fn an_excused_file_may_move_but_not_come() {
        let old = parse(RULE);
        let with = |a: &str, b: &str| looser(&old, &parse(&RULE.replace(a, b))).len();
        assert_eq!(with("app/a/b.rs", "app/c/b.rs"), 0);
        assert_eq!(with("app/a/b.rs", "app/a/c.rs"), 0);
        assert_eq!(with("app/a/b.rs", "app/a/**"), 1);
        assert_eq!(with("  # why\n  - app/a/b.rs\n", ""), 0);
        assert_eq!(with("  # why", "  - app/a/c.rs"), 1);
        assert_eq!(with("\"app/**\", ", ""), 1);
        assert_eq!(with("\"app/**\"", "\"app/a.rs\""), 1);
        assert_eq!(with("severity: error", "severity: hint"), 1);
    }
}
