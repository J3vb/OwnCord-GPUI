//! Links and paths that have to lead somewhere: relative links and anchors in
//! Markdown, and paths in backticks that start at a top folder.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;

use super::text::{File, Kind};
use super::{Problem, pattern};

/// Documents of J3vb/OwnCord that we cite by the path they have there.
const OWNCORD: &[&str] = &[
    "docs/api.md",
    "docs/protocol.md",
    "docs/schema.md",
    "docs/server-configuration.md",
];

static CODE: LazyLock<Regex> = LazyLock::new(|| pattern(r"`([^`]+)`"));
static LINK: LazyLock<Regex> = LazyLock::new(|| pattern(r"\]\(([^)\s]+)"));

/// Every path in the repository, and the anchors of its documents.
pub struct Places {
    paths: BTreeSet<String>,
    anchors: BTreeMap<String, BTreeSet<String>>,
}

impl Places {
    pub fn new(tracked: &[String], files: &[File]) -> Self {
        let mut paths = BTreeSet::new();
        for file in tracked {
            let mut path = file.as_str();
            while paths.insert(path.to_owned())
                && let Some((folder, _)) = path.rsplit_once('/')
            {
                path = folder;
            }
        }
        let documents = files.iter().filter(|f| f.kind == Kind::Markdown);
        let anchors = documents.map(|f| (f.rel.clone(), anchors(f))).collect();
        Self { paths, anchors }
    }

    /// The links in a document that lead nowhere.
    pub fn links(&self, file: &File) -> Vec<Problem> {
        let mut out = Vec::new();
        for (number, line) in file.prose() {
            let line = CODE.replace_all(line, "");
            for link in LINK.captures_iter(&line) {
                let link = &link[1];
                if link.contains(':') {
                    continue;
                }
                let (path, anchor) = link.split_once('#').unwrap_or((link, ""));
                let target = join(&file.rel, path);
                if !self.paths.contains(&target) {
                    out.push((number, format!("the link `{link}` leads to no file")));
                } else if !anchor.is_empty()
                    && self
                        .anchors
                        .get(&target)
                        .is_some_and(|a| !a.contains(anchor))
                {
                    out.push((number, format!("{target} has no heading for `#{anchor}`")));
                }
            }
        }
        out
    }

    /// The paths in backticks that do not exist, neither from the root nor
    /// from another folder: about its own tests a crate says only `tests/`.
    pub fn cited(&self, (number, line): (usize, &str)) -> Vec<Problem> {
        let missing = CODE.captures_iter(line).filter_map(|code| {
            let path = certain(code.get(1)?.as_str())?;
            let (top, _) = path.split_once('/')?;
            let below = |p: &String| p.strip_suffix(path).is_some_and(|p| p.ends_with('/'));
            let exists = OWNCORD.contains(&path)
                || self.paths.contains(path)
                || self.paths.iter().any(below);
            (self.paths.contains(top) && !exists).then(|| {
                format!(
                    "`{path}` does not exist; name what it is now, or say in words that it is gone"
                )
            })
        });
        missing.map(|what| (number, what)).collect()
    }
}

/// The part of a cited path that names one place: without arguments, a line
/// number, an item (`x.rs::name`), and what follows a `*`, `{`, `<` or `NNN`.
fn certain(code: &str) -> Option<&str> {
    let path = code.split_whitespace().next()?;
    let path = path.split(':').next()?;
    let open = [
        path.find(['*', '{', '<', '$', '[']),
        path.find("NN"),
        path.find("..."),
    ];
    let path = match open.into_iter().flatten().min() {
        Some(end) => path[..end].rsplit_once('/')?.0,
        None => path,
    };
    Some(path.trim_end_matches(['/', ',', '.', ')']))
}

/// `path` as seen from the folder of `rel`.
fn join(rel: &str, path: &str) -> String {
    if path.is_empty() {
        return rel.to_owned();
    }
    let mut parts: Vec<&str> = rel.split('/').collect();
    parts.pop();
    for part in path.trim_end_matches('/').split('/') {
        match part {
            "." => {}
            ".." => drop(parts.pop()),
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

/// The anchors GitHub gives the headings of a document.
fn anchors(file: &File) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (_, line) in file.prose().filter(|(_, line)| line.starts_with('#')) {
        let title = line.trim_start_matches('#').trim().to_lowercase();
        let slug: String = title
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
            .map(|c| if c == ' ' { '-' } else { c })
            .collect();
        let again = (1..).map(|n| format!("{slug}-{n}"));
        let free = std::iter::once(slug.clone())
            .chain(again)
            .find(|s| !out.contains(s));
        out.extend(free);
    }
    out
}
