//! The release notes in the app: the released sections of `CHANGELOG.md`.
//! Ported from J3vb/OwnCord `Client/src/features/whats-new/changelog.ts`
//! (AGPL-3.0); the notes are drawn as a message is, which covers the
//! Markdown they are written in.

use std::rc::Rc;

use gpui::{AnyElement, ElementId, IntoElement as _};
use owncord_client::types::Mentions;
use owncord_client::updater::Version;
use owncord_ui::{
    LinkOpen, NoResolve, RichAction, RichText, RichTextView, link_to_open, parse_markup,
};

/// Where the app's source, releases and issues are.
pub const REPO_URL: &str = "https://github.com/J3vb/OwnCord-GPUI";

const CHANGELOG: &str = include_str!("../../../../CHANGELOG.md");

/// One released version and its notes.
#[derive(Debug, Clone)]
pub struct Release {
    /// "1.2.0", as the app gives its own version.
    pub version: String,
    /// The notes.
    pub notes: Rc<RichText>,
}

/// The versions this build has notes for, the newest first.
#[must_use]
pub fn bundled() -> Vec<Release> {
    parse(CHANGELOG)
}

/// The sections `## v<version>` of `changelog`, in its order. What stands
/// before them and "Unreleased" are not releases.
#[must_use]
pub fn parse(changelog: &str) -> Vec<Release> {
    let mut found: Vec<(String, Vec<String>)> = Vec::new();
    let mut inside = false;
    for line in changelog.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            let version = heading.split(' ').next().and_then(|v| v.strip_prefix('v'));
            let version = version.filter(|v| Version::parse(v).is_ok());
            inside = version.is_some();
            found.extend(version.map(|v| (v.to_owned(), Vec::new())));
        } else if let Some((_, lines)) = found.last_mut().filter(|_| inside) {
            add_line(lines, line);
        }
    }
    found
        .into_iter()
        .map(|(version, lines)| Release {
            version,
            notes: joined(&lines),
        })
        .collect()
}

/// The notes of one version: its section without the heading.
#[must_use]
pub fn section_notes(section: &str) -> Rc<RichText> {
    let mut lines = Vec::new();
    for line in section.lines() {
        add_line(&mut lines, line);
    }
    joined(&lines)
}

fn joined(lines: &[String]) -> Rc<RichText> {
    Rc::new(parse_markup(lines.join("\n").trim()))
}

/// Adds a line of the file: one that only goes on where the line before was
/// broken to fit the file is put behind it.
fn add_line(lines: &mut Vec<String>, line: &str) {
    let line = line.trim_end();
    let text = line.trim_start();
    let starts =
        |s: &str| s.is_empty() || s.starts_with('#') || s.starts_with("- ") || s.starts_with("* ");
    match lines.last_mut() {
        Some(last) if !starts(text) && !last.is_empty() && !last.starts_with('#') => {
            last.push(' ');
            last.push_str(text);
        }
        _ => lines.push(line.to_owned()),
    }
}

/// The page of `version` on GitHub, with its notes and files.
#[must_use]
pub fn release_url(version: &str) -> String {
    format!("{REPO_URL}/releases/tag/v{version}")
}

/// Whether a version with this number was released: builds in between have
/// 0.0.0 or something behind the number.
#[must_use]
pub fn is_release(version: &str) -> bool {
    Version::parse(version)
        .is_ok_and(|v| v.pre.is_empty() && v.build.is_empty() && v != Version::new(0, 0, 0))
}

/// The notes as they are drawn; their links open in the browser.
#[must_use]
pub fn view(id: impl Into<ElementId>, notes: &Rc<RichText>) -> AnyElement {
    let rich = Rc::clone(notes);
    RichTextView::new(id, notes, &Mentions::default(), &NoResolve)
        .on_action(move |action, _, cx| {
            // Our own text: no question before a named link opens.
            if let RichAction::Link(ix) = action
                && let LinkOpen::Open(url) = link_to_open(&rich, ix, |_| true)
            {
                cx.open_url(&url);
            }
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "# Changelog\n\nAbout this file.\n\n## Unreleased\n\n- Not yet\n\n\
        ## v1.1.0 (2027-02-01)\n\nA line\nin two parts.\n\n### Added\n- One thing\n  that is long\n\
        - **Two** things\n\n## v1.0.0\n\nFirst.\n\n## Notes\n\nNo release.\n";

    #[test]
    fn only_released_sections_count_and_broken_lines_are_one() {
        let all = parse(FILE);
        let text = |r: &Release| r.notes.text().to_owned();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].version, "1.1.0");
        let first = text(&all[0]);
        assert!(first.contains("A line in two parts."), "{first}");
        assert!(first.contains("One thing that is long"), "{first}");
        assert!(first.contains("Two things"), "{first}");
        assert!(!first.contains("Not yet"), "{first}");
        assert_eq!(text(&all[1]), "First.");
        assert!(parse("").is_empty());
        let one = section_notes("\nA line\nin two parts.\n\n- One\n  thing\n");
        assert!(one.text().starts_with("A line in two parts."), "{one:?}");
        assert!(one.text().contains("One thing"), "{one:?}");
    }

    #[test]
    fn the_file_in_this_build_can_be_read() {
        assert!(CHANGELOG.starts_with("# Changelog"));
        for release in bundled() {
            assert!(!release.notes.text().is_empty(), "{}", release.version);
        }
    }

    #[test]
    fn a_build_in_between_has_no_page_of_its_own() {
        assert!(is_release("1.0.0"));
        for not in ["0.0.0", "1.0.0-rc.1", "1.0.0+5", "main"] {
            assert!(!is_release(not), "{not}");
        }
    }
}
