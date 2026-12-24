//! `check-unused`: a `pub` item, a variant of a `pub` enum or a UI text that
//! nothing names. The compiler sees one crate at a time, so it cannot tell.
//!
//! It goes by name: an item is unused when its name stands nowhere else in
//! our code. One that shares its name with another is missed, never the other
//! way round.

use std::collections::HashMap;
use std::sync::LazyLock;

use anyhow::Result;
use regex::Regex;

use crate::docs::{
    pattern,
    text::{Kind, code},
};
use crate::source;
use crate::workspace::Workspace;

/// The table of UI texts, where a key is declared as `Name = "text";`.
const TEXTS: &str = "app/owncord-ui/src/text/";

static ITEM: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"\bpub (?:const |async |unsafe )*(?:fn|const|static|struct|enum|trait|type) (\w+)")
});
// rustfmt puts the closing brace where the line of the enum starts.
static ENUM: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?ms)^pub enum \w+[^{]*\{(.*?)^\}"));
static VARIANT: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m)^    ([A-Z]\w*)\s*(?:[,({=]|$)"));
static KEY: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?m)^    (\w+) =\s"));
static WORD: LazyLock<Regex> = LazyLock::new(|| pattern(r"\w+"));

/// `(file, name)` of what is declared and named nowhere else.
fn unused(files: &[(String, String)]) -> Vec<(&str, &str)> {
    let mut named: HashMap<&str, usize> = HashMap::new();
    for word in files.iter().flat_map(|(_, code)| WORD.find_iter(code)) {
        *named.entry(word.as_str()).or_default() += 1;
    }
    let mut out = Vec::new();
    for (rel, code) in files {
        let keys = rel.starts_with(TEXTS).then(|| KEY.captures_iter(code));
        let enums = ENUM
            .captures_iter(code)
            .filter_map(|c| Some(c.get(1)?.as_str()));
        let declared = ITEM
            .captures_iter(code)
            .chain(enums.flat_map(|body| VARIANT.captures_iter(body)))
            .chain(keys.into_iter().flatten());
        let names = declared.filter_map(|c| Some(c.get(1)?.as_str()));
        out.extend(names.filter(|n| named[n] == 1).map(|n| (rel.as_str(), n)));
    }
    out
}

pub fn run(ws: &Workspace) -> Result<Vec<String>> {
    let mut files = Vec::new();
    for rel in source::tracked(ws)? {
        if Kind::of(&rel) == Some(Kind::Rust) && source::is_ours(&rel) {
            let text = std::fs::read_to_string(ws.path(&rel))?;
            // Of a text its key counts, not its words.
            let code = code(&text, !rel.starts_with(TEXTS));
            files.push((rel, code));
        }
    }
    let found = unused(&files).into_iter();
    Ok(found
        .map(|(rel, name)| {
            format!(
                "{rel}: nothing names `{name}`; delete it, or name a variant that only \
                 serde makes where it is read"
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(files: &[(&str, &str)]) -> Vec<String> {
        let files: Vec<_> = files
            .iter()
            .map(|(rel, code)| ((*rel).to_owned(), (*code).to_owned()))
            .collect();
        let found = unused(&files).into_iter();
        found.map(|(_, name)| name.to_owned()).collect()
    }

    #[test]
    fn an_item_named_in_another_crate_or_an_attribute_is_used() {
        let a = "pub fn one() {}\npub const fn two() {}\npub struct Three;\npub async fn four() {}";
        let b = "use a::one;\n#[serde(default = \"two\")]\nstruct S;";
        assert_eq!(names(&[("a.rs", a), ("b.rs", b)]), ["Three", "four"]);
    }

    #[test]
    fn a_variant_nobody_makes_is_unused() {
        let a = "pub enum Why {\n    Left,\n    #[error(\"x\")]\n    Kicked,\n    Lost(u8),\n    \
                 Gone { at: u8 },\n}\nenum Own {\n    Private,\n}";
        let found = names(&[("a.rs", a), ("b.rs", "Why::Left, Why::Gone { at: 1 }")]);
        assert_eq!(found, ["Kicked", "Lost"]);
    }

    #[test]
    fn a_text_nobody_shows_is_unused() {
        let texts = "keys! {\n    Send = \"Go\";\n    Gone =\n        \"Away\";\n}";
        let found = names(&[
            ("app/owncord-ui/src/text/a.rs", texts),
            ("b.rs", "Key::Send"),
        ]);
        assert_eq!(found, ["Gone"]);
    }
}
