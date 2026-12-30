//! `check-words`: every text of the app is, letter by letter, one of the
//! current client (D-597, D-713).
//!
//! `xtask/words/current.json` holds the texts of the current client at the
//! commit in `xtask/words/OWNCORD_COMMIT`; `scripts/update-words.sh` writes
//! both. A text that is not there stands in `xtask/words/list.toml`, which
//! says why.

mod catalog;
mod list;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result};

use crate::source;
use crate::workspace::Workspace;
use catalog::Texts;
use list::List;

const CURRENT: &str = "xtask/words/current.json";
const LIST: &str = "xtask/words/list.toml";
const TABLE: &str = "app/owncord-ui/src/text/";

/// The app's texts: key, and text with the file it is in.
type Table = BTreeMap<String, Entry>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    text: String,
    file: String,
}

/// One row of `keys!`.
struct Row(syn::Ident, syn::LitStr);

impl syn::parse::Parse for Row {
    fn parse(input: syn::parse::ParseStream) -> syn::Result<Self> {
        input.call(syn::Attribute::parse_outer)?;
        let name = input.parse()?;
        input.parse::<syn::Token![=]>()?;
        Ok(Self(name, input.parse()?))
    }
}

/// The texts of one file of the table.
fn keys(file: &str, text: &str) -> Result<Table> {
    use syn::parse::Parser as _;
    use syn::punctuated::Punctuated;
    let mut out = Table::new();
    for item in syn::parse_file(text)?.items {
        if let syn::Item::Macro(item) = item
            && item.mac.path.is_ident("keys")
        {
            let rows = Punctuated::<Row, syn::Token![;]>::parse_terminated;
            for Row(name, text) in rows.parse2(item.mac.tokens)? {
                let (text, file) = (text.value(), file.to_owned());
                out.insert(name.to_string(), Entry { text, file });
            }
        }
    }
    Ok(out)
}

fn read_table(ws: &Workspace) -> Result<Table> {
    let mut out = Table::new();
    for rel in source::tracked(ws)? {
        if rel.starts_with(TABLE) && rel.ends_with(".rs") {
            let text = std::fs::read_to_string(ws.path(&rel))?;
            out.extend(keys(&rel, &text).with_context(|| format!("parsing {rel}"))?);
        }
    }
    Ok(out)
}

/// The current client's texts, by name and by how they read.
struct Current {
    texts: Texts,
    /// What the app may write for each of them.
    shapes: BTreeSet<String>,
    /// How they read themselves.
    plain: BTreeSet<String>,
    /// The name of a text by its words alone.
    words: BTreeMap<String, String>,
}

impl Current {
    fn new(texts: Texts) -> Self {
        let shapes = texts.iter().flat_map(|(name, text)| forms(name, text));
        let shapes = shapes.collect();
        let plain = texts.values().map(|text| shape(text.trim())).collect();
        let words = texts.iter().map(|(name, text)| (words(text), name.clone()));
        let words = words.collect();
        Self {
            texts,
            shapes,
            plain,
            words,
        }
    }

    fn read(ws: &Workspace) -> Result<Self> {
        let text = std::fs::read_to_string(ws.path(CURRENT));
        let text = text.with_context(|| format!("reading {CURRENT}"))?;
        Ok(Self::new(serde_json::from_str(&text)?))
    }

    /// Whether `text` is one of them. A number in it may stand where the
    /// current client has a value: "2 to 32" for "{min} to {max}".
    fn has(&self, text: &str) -> bool {
        self.shapes.contains(&shape(text)) || self.plain.contains(&shape(&unnumbered(text)))
    }

    /// The text with the same words in other letters. One or two words stand
    /// in many places ("Edit", "Members"), so they say nothing.
    fn same_words(&self, text: &str) -> Option<&String> {
        let mine = words(text);
        let count = mine.split(' ').filter(|word| *word != "x").count();
        (count >= 3).then(|| self.words.get(&mine)).flatten()
    }

    /// The text that shares most of its words with `text`, if it is most of
    /// them.
    fn nearest(&self, text: &str) -> Option<(&String, &String)> {
        let set = |text: &str| -> BTreeSet<String> {
            words(text).split(' ').map(str::to_owned).collect()
        };
        let mine = set(text);
        let share = |(_, other): &(&String, &String)| {
            let other = set(other);
            let all = mine.union(&other).count().max(1);
            mine.intersection(&other).count() * 100 / all
        };
        let best = self.texts.iter().max_by_key(share)?;
        (share(&best) >= 50).then_some(best)
    }
}

/// What the app may write for a text of the current client: the text for one
/// thing with the 1 in it, and one text for a row of them that differ only in
/// their number.
fn forms(name: &str, text: &str) -> BTreeSet<String> {
    let text = text.trim();
    let mut out = BTreeSet::from([shape(text)]);
    if name.ends_with("#one") {
        out.insert(shape(&text.replace("{count}", "1")));
    }
    out.insert(shape(&unnumbered(text)));
    out
}

/// A text with a value for each number in it.
fn unnumbered(text: &str) -> String {
    let digit = |c: char| c.is_ascii_digit();
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(digit) {
        out.push_str(&rest[..at]);
        out.push_str("{}");
        rest = rest[at..].trim_start_matches(digit);
    }
    out + rest
}

/// A text with its values unnamed: `{name}` here may be `{user}` there.
fn shape(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        out.push_str("{}");
        rest = after.split_once('}').map_or("", |(_, after)| after);
    }
    out.push_str(rest);
    out
}

/// The words of a text alone: no capitals, no signs.
fn words(text: &str) -> String {
    let text = shape(text)
        .replace("{}", " x ")
        .replace(['\'', '\u{2019}'], "");
    let words = text.split(|c: char| !c.is_alphanumeric());
    let words: Vec<_> = words.filter(|word| !word.is_empty()).collect();
    words.join(" ").to_lowercase()
}

/// What is wrong with the texts, given the list.
fn problems(table: &Table, current: &Current, list: &List) -> Vec<String> {
    let mut out = Vec::new();
    for (key, Entry { text, file }) in table {
        let at = format!("{file}: {key} = {text:?}");
        let there = |name: &str| current.texts.get(name).map_or("", String::as_str);
        if list.is_kept(key) || current.has(text) {
        } else if list.is_own(key) {
            if let Some(name) = current.same_words(text) {
                out.push(format!(
                    "{at}: is listed as our own, but `{name}` says {:?}. Write it like that",
                    there(name)
                ));
            }
        } else {
            let near = current
                .nearest(text)
                .map_or_else(String::new, |(name, text)| {
                    format!(". The nearest is {text:?} (`{name}`)")
                });
            out.push(format!(
                "{at}: not a text of the current client{near}. Copy its text letter by letter; \
                 if it has none for this, list the key under `own` in {LIST}"
            ));
        }
    }
    out
}

/// The list without the rows that are no longer needed.
fn needed(table: &Table, current: &Current, list: &List) -> List {
    let new = |key: &String| {
        let entry = table.get(key);
        entry.is_some_and(|entry| !current.has(&entry.text))
    };
    let mut out = list.clone();
    out.retain_groups(new);
    out
}

fn read_list(ws: &Workspace) -> Result<List> {
    let text = std::fs::read_to_string(ws.path(LIST)).with_context(|| format!("reading {LIST}"))?;
    List::parse(&text).with_context(|| format!("parsing {LIST}"))
}

pub fn run(ws: &Workspace) -> Result<Vec<String>> {
    let (table, current, list) = (read_table(ws)?, Current::read(ws)?, read_list(ws)?);
    let problems = problems(&table, &current, &list);
    if problems.is_empty() {
        let spare = list.len() - needed(&table, &current, &list).len();
        if spare > 0 {
            println!("{LIST}: {spare} row(s) can go (`cargo xtask update-lists`)");
        }
    }
    Ok(problems)
}

/// Takes the rows off the list that are no longer needed. It adds none.
pub fn update(ws: &Workspace) -> Result<Vec<String>> {
    let list = needed(&read_table(ws)?, &Current::read(ws)?, &read_list(ws)?);
    std::fs::write(ws.path(LIST), list.render()).with_context(|| format!("writing {LIST}"))?;
    println!("{LIST}: {} rows", list.len());
    Ok(Vec::new())
}

/// The rows of the list that are looser than at `revision`.
pub fn compare(ws: &Workspace, revision: &str) -> Result<Vec<String>> {
    let Some(text) = source::at_revision(ws, revision, LIST)? else {
        return Ok(Vec::new());
    };
    let base = List::parse(&text).with_context(|| format!("parsing {LIST} at {revision}"))?;
    Ok(list::looser(&base, &read_list(ws)?))
}

/// Writes the texts of the OwnCord checkout at `folder` to the file `to`.
pub fn copy(folder: &str, to: &str) -> Result<Vec<String>> {
    let texts = catalog::read(Path::new(folder))?;
    let mut json = serde_json::to_string_pretty(&texts)?;
    json.push('\n');
    std::fs::write(to, json).with_context(|| format!("writing {to}"))?;
    println!("{to}: {} texts", texts.len());
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(rows: &[(&str, &str)]) -> Table {
        let body: String = (rows.iter())
            .map(|(key, text)| format!("/// Why.\n{key} = {text:?};\n"))
            .collect();
        keys("a.rs", &format!("//! A.\n\nkeys! {{\n{body}}}\n")).unwrap()
    }

    fn current(rows: &[(&str, &str)]) -> Current {
        let owned = |(name, text): &(&str, &str)| ((*name).to_owned(), (*text).to_owned());
        Current::new(rows.iter().map(owned).collect())
    }

    fn list(text: &str) -> List {
        List::parse(text).unwrap()
    }

    #[test]
    fn a_text_is_the_same_letter_by_letter_or_on_the_list() {
        let there = current(&[
            ("a.copy", "Copy Link"),
            ("a.hello", "Hello {user}"),
            ("a.failed", "Failed to save."),
        ]);
        let same = table(&[("Copy", "Copy Link"), ("Hello", "Hello {name}")]);
        assert_eq!(problems(&same, &there, &List::default()).len(), 0);

        let other = table(&[("Copy", "Copy link")]);
        let found = problems(&other, &there, &List::default());
        assert!(found[0].contains("\"Copy Link\" (`a.copy`)"), "{found:?}");

        let listed = list("[[kept]]\nwhy = \"b\"\nkeys = [\"Copy\"]\n");
        assert_eq!(problems(&other, &there, &listed).len(), 0);
    }

    #[test]
    fn a_number_may_stand_for_the_texts_of_a_row() {
        let there = current(&[
            ("a.15m", "For 15 Minutes"),
            ("a.day#one", "{count} day"),
            ("a.call", " Call"),
        ]);
        let ours = table(&[
            ("Minutes", "For {count} Minutes"),
            ("Day", "1 day"),
            ("Call", "Call"),
        ]);
        assert_eq!(problems(&ours, &there, &List::default()).len(), 0);
        let other = table(&[("Minutes", "For 20 Minutes")]);
        assert_eq!(problems(&other, &there, &List::default()).len(), 1);
    }

    // A number of ours stands for a value of theirs, not for another number.
    #[test]
    fn a_number_may_stand_where_a_value_is() {
        let there = current(&[
            ("a.name", "{min}\u{2013}{max} characters"),
            ("a.15m", "For 15 Minutes"),
        ]);
        let ours = table(&[("Name", "2\u{2013}32 characters")]);
        assert_eq!(problems(&ours, &there, &List::default()).len(), 0);
        let ours = table(&[("Name", "2 to 32 characters"), ("Mute", "For 20 Minutes")]);
        assert_eq!(problems(&ours, &there, &List::default()).len(), 2);
    }

    // Edge case: a text of our own that the current client has in other
    // letters is a difference, whatever the list says.
    #[test]
    fn a_text_of_our_own_is_not_one_of_theirs_in_other_letters() {
        let there = current(&[("a.copy", "Copy The Link\u{2026}"), ("a.edit", "Edit")]);
        let own = list("[[own]]\nwhy = \"b\"\nkeys = [\"Copy\"]\n");
        let kept = list("[[kept]]\nwhy = \"b\"\nkeys = [\"Copy\"]\n");
        let ours = table(&[("Copy", "Copy the link...")]);
        assert_eq!(problems(&ours, &there, &own).len(), 1);
        assert_eq!(problems(&ours, &there, &kept).len(), 0);
        let ours = table(&[("Copy", "edit")]);
        assert_eq!(problems(&ours, &there, &own).len(), 0);
    }

    #[test]
    fn a_row_goes_when_its_text_is_there_or_its_key_gone() {
        let there = current(&[("a.stop", "Stop")]);
        let rows = list(
            "[[kept]]\nwhy = \"x\"\nkeys = [\"A\", \"B\"]\n\
             [[own]]\nwhy = \"x\"\nkeys = [\"D\", \"E\"]\n",
        );
        let ours = table(&[("A", "Stop"), ("B", "End"), ("E", "Ours")]);
        let left = needed(&ours, &there, &rows);
        assert!(left.is_kept("B") && !left.is_kept("A"));
        assert!(left.is_own("E") && !left.is_own("D"));
    }
}
