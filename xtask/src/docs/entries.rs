//! The form of an entry file (`docs/decisions/README.md`, section 16 of
//! `docs/architecture/README.md`).

use super::text::File;
use super::{ENTRIES, Problem};

const FIELDS: &[&str] = &["Symptom", "Cause", "Fix", "Date"];
const STATUS: &[&str] = &["open", "workaround", "accepted", "resolved"];

/// Whether a line gives a field, `- Fix: ` or `- Fix (test): `.
fn gives(line: &str, field: &str) -> bool {
    let rest = line.strip_prefix("- ").and_then(|l| l.strip_prefix(field));
    rest.is_some_and(|rest| {
        rest.starts_with(": ") || rest.starts_with(" (") && rest.contains("): ")
    })
}

/// The id an entry file is named after; `None` for another name.
pub fn id(rel: &str) -> Option<&str> {
    ENTRIES.iter().find_map(|(folder, family)| {
        let id = rel.strip_prefix(folder)?.strip_suffix(".md")?;
        let number = id.strip_prefix(family)?.strip_prefix('-')?;
        let digits = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
        digits.then_some(id)
    })
}

pub fn problems(file: &File) -> Vec<Problem> {
    let Some((folder, family)) = ENTRIES.iter().find(|(f, _)| file.rel.starts_with(f)) else {
        return Vec::new();
    };
    if file.rel.ends_with("/README.md") {
        return Vec::new();
    }
    let Some(id) = id(&file.rel) else {
        return vec![(1, format!("name the file {folder}{family}-NNN.md"))];
    };
    let mut out = Vec::new();
    let title = file.text.lines().next().unwrap_or_default();
    let title = title.strip_prefix(&format!("# {id} "));
    if title.is_none_or(|title| title.trim().is_empty()) {
        out.push((1, format!("make the first line `# {id} Short title`")));
    }
    let starting = |start: &str| file.prose().find(|(_, line)| line.starts_with(start));
    match id.split('-').next().unwrap_or_default() {
        "D" | "O" if starting("Reason:").is_none() => {
            out.push((1, "add a paragraph that starts with `Reason:`".to_owned()));
        }
        "G" => {
            for field in FIELDS {
                if !file.prose().any(|(_, line)| gives(line, field)) {
                    out.push((1, format!("add the line `- {field}: ...`")));
                }
            }
            if let Some((number, line)) = starting("- Date: ")
                && !has_status(line)
            {
                let words = STATUS.join(", ");
                out.push((number, format!("end with `; Status: ` and one of {words}")));
            }
        }
        _ => {}
    }
    out
}

fn has_status(line: &str) -> bool {
    let status = line.split_once("; Status: ").map_or("", |(_, rest)| rest);
    let word = status.split(|c: char| !c.is_ascii_alphabetic()).next();
    word.is_some_and(|word| STATUS.contains(&word))
}
