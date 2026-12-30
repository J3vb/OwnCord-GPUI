//! Reads the texts of the current client from a checkout of J3vb/OwnCord: the
//! catalogs of `Client/src/i18n/` and the constants of
//! `Client/src-tauri/src/text.rs`.
//!
//! A catalog is an object with literal texts, `defineCatalog("name", { ... })`.
//! Anything else in it is an error, so that no text is left out in silence.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};

/// The texts by name: `catalog.key`, with `#one` behind it for a plural form.
pub type Texts = BTreeMap<String, String>;

/// Catalogs for a phone or the web page only.
const ELSEWHERE: &[&str] = &["portal", "pushNotice"];

/// Every text of the checkout at `folder`.
pub fn read(folder: &Path) -> Result<Texts> {
    let i18n = folder.join("Client/src/i18n");
    let mut files = BTreeMap::new();
    let entries =
        std::fs::read_dir(&i18n).with_context(|| format!("reading {}", i18n.display()))?;
    for entry in entries {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if let Some(name) = name.strip_suffix(".ts")
            && !name.ends_with(".test")
            // It defines `defineCatalog` and has no texts.
            && name != "format"
        {
            files.insert(name.to_owned(), std::fs::read_to_string(&path)?);
        }
    }
    let mut texts = catalogs(&files)?;
    let native = std::fs::read_to_string(folder.join("Client/src-tauri/src/text.rs"))?;
    texts.extend(constants(&native)?);
    texts.retain(|name, _| {
        let catalog = name.split('.').next().unwrap_or_default();
        !ELSEWHERE.contains(&catalog) && !name.contains("ndroid")
    });
    Ok(texts)
}

/// The texts of the catalogs among `files`, by file name without its ending.
fn catalogs(files: &BTreeMap<String, String>) -> Result<Texts> {
    const START: &str = "defineCatalog(\"";
    let mut out = Texts::new();
    for (file, text) in files {
        for (at, _) in text.match_indices(START) {
            let rest = text.get(at + START.len()..).unwrap_or_default();
            let (catalog, rest) = rest.split_once('"').context("a catalog without a name")?;
            let rest = rest.trim_start().strip_prefix(',').unwrap_or(rest);
            Reader { rest, files }
                .object(catalog, '.', &mut out)
                .with_context(|| format!("{file}.ts, catalog `{catalog}`"))?;
        }
    }
    Ok(out)
}

/// The string constants of a Rust file, as `native.NAME`.
fn constants(text: &str) -> Result<Texts> {
    let file = syn::parse_file(text).context("parsing text.rs")?;
    let consts = file.items.into_iter().filter_map(|item| match item {
        syn::Item::Const(item) => match *item.expr {
            syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(text),
                ..
            }) => Some((format!("native.{}", item.ident), text.value())),
            _ => None,
        },
        _ => None,
    });
    Ok(consts.collect())
}

/// Reads an object literal of TypeScript.
struct Reader<'a> {
    rest: &'a str,
    /// The files that `...name` may name.
    files: &'a BTreeMap<String, String>,
}

impl<'a> Reader<'a> {
    /// `{ key: "text", key: { one: "text" }, ...others }`, each text under
    /// `name`, `join` and its key.
    fn object(&mut self, name: &str, join: char, out: &mut Texts) -> Result<()> {
        self.expect("{")?;
        while !self.take("}") {
            if self.take("...") {
                self.others(name, out)?;
            } else {
                let key = match self.rest.chars().next() {
                    Some('"' | '\'') => self.text()?,
                    _ => self.word()?.to_owned(),
                };
                let name = format!("{name}{join}{key}");
                self.expect(":")?;
                if self.rest.starts_with('{') {
                    self.object(&name, '#', out)?;
                } else {
                    let text = self.text().with_context(|| format!("`{name}`"))?;
                    out.insert(name, text);
                }
            }
            if !self.take(",") {
                self.expect("}")?;
                break;
            }
        }
        Ok(())
    }

    /// `...name`: the object of that name in the file of that name.
    fn others(&mut self, name: &str, out: &mut Texts) -> Result<()> {
        let from = self.word()?;
        let start = format!("const {from} = ");
        let text = self.files.get(from).map_or("", String::as_str);
        let (_, rest) = text
            .split_once(&start)
            .with_context(|| format!("no file {from}.ts with `{from}`"))?;
        let files = self.files;
        Reader { rest, files }.object(name, '.', out)
    }

    fn word(&mut self) -> Result<&'a str> {
        let is_end = |c: char| !c.is_alphanumeric() && c != '_';
        let end = self.rest.find(is_end).unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        if word.is_empty() {
            bail!("no name at `{}`", self.near());
        }
        self.rest = rest;
        self.skip();
        Ok(word)
    }

    /// A text in quotes; its escapes are read as JavaScript does.
    fn text(&mut self) -> Result<String> {
        let mut chars = self.rest.chars();
        let quote = chars.next().filter(|c| matches!(c, '"' | '\''));
        let quote = quote.ok_or_else(|| anyhow!("no text at `{}`", self.near()))?;
        let mut out = String::new();
        loop {
            match chars.next() {
                Some('\\') => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('u') => out.push(unicode(&mut chars)?),
                    Some(c) if !c.is_alphanumeric() => out.push(c),
                    other => bail!("the escape `\\{}`", other.unwrap_or(' ')),
                },
                Some(c) if c == quote => break,
                Some(c) => out.push(c),
                None => bail!("a text without an end"),
            }
        }
        self.rest = chars.as_str();
        self.skip();
        Ok(out)
    }

    /// Whether `sign` comes next; it is passed then.
    fn take(&mut self, sign: &str) -> bool {
        self.skip();
        let Some(rest) = self.rest.strip_prefix(sign) else {
            return false;
        };
        self.rest = rest;
        self.skip();
        true
    }

    fn expect(&mut self, sign: &str) -> Result<()> {
        if !self.take(sign) {
            bail!("no `{sign}` at `{}`", self.near());
        }
        Ok(())
    }

    /// Passes blanks and comments.
    fn skip(&mut self) {
        loop {
            self.rest = self.rest.trim_start();
            let end = if self.rest.starts_with("//") {
                "\n"
            } else if self.rest.starts_with("/*") {
                "*/"
            } else {
                return;
            };
            self.rest = self.rest.split_once(end).map_or("", |(_, rest)| rest);
        }
    }

    /// The next few letters, for a message.
    fn near(&self) -> String {
        self.rest.chars().take(30).collect()
    }
}

/// The four digits or `{...}` behind `\u`.
fn unicode(chars: &mut std::str::Chars) -> Result<char> {
    let rest = chars.as_str();
    let (code, rest) = match rest.strip_prefix('{') {
        Some(rest) => rest.split_once('}'),
        None => rest.split_at_checked(4),
    }
    .context("a `\\u` without a number")?;
    *chars = rest.chars();
    let code = u32::from_str_radix(code, 16)?;
    char::from_u32(code).with_context(|| format!("`\\u{code:x}` is not a letter"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(files: &[(&str, &str)]) -> Result<Texts> {
        let files = files
            .iter()
            .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()));
        catalogs(&files.collect())
    }

    #[test]
    fn a_catalog_is_read_with_its_plurals_and_its_parts() {
        let texts = read(&[
            (
                "shell",
                r#"/** defineCatalog in words */
                export const shellText = /* @__PURE__ */ defineCatalog("shell", {
                  // "old": "gone",
                  "dm.all": "All of {name}'s \"DMs\"\u2026", // why
                  plain:
                    'It\'s one // not a comment',
                  "dm.unread": { one: "{count} unread", other: "{count} unreads" },
                  ...moreEntries,
                });
                const other = { a: 1 };"#,
            ),
            (
                "moreEntries",
                "export const moreEntries = {\n  \"more.a\": \"A\",\n} as const;\n",
            ),
        ])
        .unwrap();
        let want = [
            ("shell.dm.all", "All of {name}'s \"DMs\"\u{2026}"),
            ("shell.dm.unread#one", "{count} unread"),
            ("shell.dm.unread#other", "{count} unreads"),
            ("shell.more.a", "A"),
            ("shell.plain", "It's one // not a comment"),
        ];
        let got: Vec<_> = texts
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(got, want);
    }

    // Edge case: a text that is put together in code would be missed.
    #[test]
    fn what_is_not_a_plain_text_is_an_error() {
        for value in ["`a`", "\"a\" + b", "name", "\"a", "\"\\x41\""] {
            let text = format!("defineCatalog(\"a\", {{ b: {value} }})");
            assert!(read(&[("a", &text)]).is_err(), "{value}");
        }
        assert!(read(&[("a", "defineCatalog(\"a\", { ...gone })")]).is_err());
    }

    #[test]
    fn the_constants_of_the_native_part_are_texts() {
        let text = "pub const A: &str = \"Quit\";\nconst N: u8 = 1;\nfn f() {}\n";
        let texts = constants(text).unwrap();
        assert_eq!(texts.get("native.A").map(String::as_str), Some("Quit"));
        assert_eq!(texts.len(), 1);
    }
}
