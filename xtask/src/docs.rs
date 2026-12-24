//! `check-docs`: what documents and comments point at exists, and a reader of
//! the public repository can follow it.
//!
//! - an id (`D-12`, `TLS-1`) is one this repository defines;
//! - a comment names no work package, lane, review or private place;
//! - an entry file has the form of `docs/decisions/README.md`;
//! - links, and paths in backticks from a top folder, lead somewhere.

mod entries;
mod ids;
mod links;
pub mod text;
mod words;

use anyhow::{Context, Result};
use regex::Regex;

use crate::source;
use crate::workspace::Workspace;
use text::{File, Kind};

/// The folders with one file per entry, and the family of its ids.
const ENTRIES: &[(&str, &str)] = &[
    ("docs/decisions/", "D"),
    ("docs/decisions/", "O"),
    ("docs/gotchas/", "G"),
    ("docs/design/", "UI"),
];

#[expect(clippy::expect_used, reason = "every pattern is a constant")]
pub fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("a fixed pattern")
}

/// What is wrong at a line.
type Problem = (usize, String);

/// Reports of work that is done: they name what was there then.
const HISTORY: &str = "docs/history/";

/// Every problem in `files`, as `file:line: what`. `tracked` is every path of
/// the repository, also of files that are not read.
fn check(tracked: &[String], files: &[File]) -> Vec<String> {
    let ids = ids::Ids::read(files);
    let places = links::Places::new(tracked, files);
    let mut out = Vec::new();
    for file in files {
        let mut found = entries::problems(file);
        for line in file.lines() {
            found.extend(ids.problems(line));
            if !file.rel.starts_with(HISTORY) {
                found.extend(places.cited(line));
            }
            if file.kind != Kind::Markdown {
                found.extend(words::problems(line));
            }
        }
        if file.kind == Kind::Markdown {
            found.extend(places.links(file));
        }
        found.sort();
        let rel = &file.rel;
        out.extend(
            found
                .into_iter()
                .map(|(line, what)| format!("{rel}:{line}: {what}")),
        );
    }
    out
}

pub fn run(ws: &Workspace) -> Result<Vec<String>> {
    let tracked = source::tracked(ws)?;
    let mut files = Vec::new();
    for rel in &tracked {
        if let Some(kind) = Kind::of(rel).filter(|_| source::is_ours(rel)) {
            let text = std::fs::read_to_string(ws.path(rel));
            let text = text.with_context(|| format!("reading {rel}"))?;
            files.push(File {
                rel: rel.clone(),
                kind,
                text,
            });
        }
    }
    Ok(check(&tracked, &files))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the check says about these files, without the advice after `;`.
    fn found(files: &[(&str, &str)]) -> Vec<String> {
        let read = |(rel, text): &(&str, &str)| File {
            rel: (*rel).to_owned(),
            kind: Kind::of(rel).unwrap(),
            text: (*text).to_owned(),
        };
        let files: Vec<File> = files.iter().map(read).collect();
        let tracked: Vec<String> = files.iter().map(|f| f.rel.clone()).collect();
        let short = |s: String| s.split(';').next().unwrap_or_default().to_owned();
        check(&tracked, &files).into_iter().map(short).collect()
    }

    #[test]
    fn an_id_has_a_definition_or_is_a_standard() {
        let design = "- **TLS-1..3** One.\n| B1c | Two |\n### G-7 Three\n";
        let decision = "# D-12 Four\n\nReason: five.\n";
        let code = "// TLS-3, B1c, G-7, D-12, SHA-256 and H264\n// TLS-4, B2, D-13, OC-9\n";
        let files = [
            ("docs/architecture/02-crates.md", design),
            ("docs/decisions/D-12.md", decision),
            ("app/a.rs", code),
        ];
        let missing = |id| format!("app/a.rs:2: nothing defines {id}");
        let mut want: Vec<_> = ["B2", "D-13", "TLS-4"].map(missing).into();
        want.insert(0, "app/a.rs:2: OC-9 is no id of this repository".to_owned());
        assert_eq!(found(&files), want);
    }

    #[test]
    fn a_comment_does_not_name_the_plan_and_a_document_may() {
        let text = "# built in lane B, see #123\na = 1 # colour 123\n";
        let files = [
            ("a.toml", text),
            ("docs/plan.md", "Lane B, #123, phase 2\n"),
        ];
        let want = [
            "a.toml:1: `#123` names a pull request, or another project's issue without its address",
            "a.toml:1: `lane B` names a lane of the work",
        ];
        assert_eq!(found(&files), want);
    }

    #[test]
    fn an_entry_has_its_form() {
        let good = "# G-1 Title\n\n- Symptom: a\n- Cause: b\n- Fix (for now): c\n\
                    - Date: 2026-12-24; Status: resolved (2026-12-24); see d.\n- Refs: e\n";
        let bad = good
            .replace("resolved", "fixed")
            .replace("- Cause: b", "- Causes");
        let files = [
            ("docs/gotchas/G-1.md", good),
            ("docs/gotchas/G-2.md", &bad),
            ("docs/decisions/D-1.md", "# D-1 Title\n"),
            ("docs/decisions/O-2.md", "# O-2 Title\n\nReason: one.\n"),
            ("docs/decisions/new.md", ""),
            ("docs/decisions/README.md", "# Entries\n"),
        ];
        let want = [
            "docs/gotchas/G-2.md:1: add the line `- Cause: ...`",
            "docs/gotchas/G-2.md:1: make the first line `# G-2 Short title`",
            "docs/gotchas/G-2.md:6: end with `",
            "docs/decisions/D-1.md:1: add a paragraph that starts with `Reason:`",
            "docs/decisions/new.md:1: name the file docs/decisions/D-NNN.md",
        ];
        assert_eq!(found(&files), want);
    }

    #[test]
    fn a_link_leads_to_a_file_and_a_heading() {
        let text = "[a](../README.md#the-first-one) [b](#its-own) [c](https://x.y/z)\n\
                    [d](gone.md) [e](../README.md#gone) `[f](code.md)`\n## It's own\n";
        let files = [("README.md", "# The `first` one\n"), ("docs/a.md", text)];
        let want = [
            "docs/a.md:2: README.md has no heading for `#gone`",
            "docs/a.md:2: the link `gone.md` leads to no file",
        ];
        assert_eq!(found(&files), want);
    }

    // Edge case: only the part of a path that names one place has to exist,
    // and a folder that is not ours (`src/`, `Client/`) is not looked at.
    #[test]
    fn a_cited_path_exists() {
        let good = "// `app/x/src/a.rs:12`, `app/x/src/a.rs::name`, `tests/b.rs`, `app/*/src/`\n\
                    // `tests/run.sh --all`, `app/{x,y}/a.rs`, `app/x/NN.md`, `src/a.rs`\n\
                    // `Client/src/a.ts`, `docs/protocol.md`\n";
        let files = [
            ("app/x/src/a.rs", good),
            ("app/x/tests/b.rs", "// `app/x/src/b.rs` and `app/y/*.rs`\n"),
            ("tests/run.sh", ""),
            ("docs/a.md", ""),
        ];
        let want = [
            "app/x/tests/b.rs:1: `app/x/src/b.rs` does not exist",
            "app/x/tests/b.rs:1: `app/y` does not exist",
        ];
        assert_eq!(found(&files), want);
    }
}
