//! `notices <file.json>`: the part of `third-party-notices.html` about the Rust
//! libraries, from what `cargo about generate --format json` found. cargo-about
//! picks one text for each licence a library is under. What it leaves out is
//! added here: the notices a library ships beside its licence, the texts it
//! could not match and put a blank form in place of, who holds the copyright
//! where the form has a blank, and Rust's own standard library.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use regex::{Captures, Regex};
use serde::Deserialize;

use crate::workspace::Workspace;

const HOLDERS: &str = "packaging/notices/holders.toml";
const PATCHES: &str = "https://github.com/J3vb/OwnCord-GPUI/tree/main/patches";

#[derive(Deserialize)]
struct About {
    licenses: Vec<Licence>,
    crates: Vec<Listed>,
}

#[derive(Deserialize)]
struct Licence {
    name: String,
    text: String,
    /// `None` for cargo-about's own form of the licence.
    source_path: Option<PathBuf>,
    used_by: Vec<User>,
}

#[derive(Deserialize)]
struct User {
    #[serde(rename = "crate")]
    package: Id,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
struct Id {
    name: String,
    version: String,
}

#[derive(Deserialize)]
struct Listed {
    package: Package,
    /// The licence expression.
    license: String,
}

#[derive(Deserialize)]
struct Package {
    #[serde(flatten)]
    id: Id,
    manifest_path: PathBuf,
    repository: Option<String>,
    authors: Vec<String>,
}

/// A file with a licence or a notice in it that a library ships.
struct Shipped {
    /// Its path in the library.
    path: String,
    text: String,
}

/// A library with what it ships.
struct Library {
    listed: Listed,
    files: Vec<Shipped>,
}

static LICENCE_FILE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?i)^(licen[cs]e|unlicen[cs]e|copying|notice|attribution|third.?party|ofl)|[-_.]licen[cs]e",
    )
});
static NOTICE_FILE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)notice|attribution|third.?party"));
static BLANK: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)<(owner|copyright holders?|name of author)>"));
static PRE: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?s)<pre>(.*?)</pre>"));
static BODY: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?s)<body>(.*)</body>"));

#[expect(clippy::expect_used, reason = "the patterns are constants")]
fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("a valid pattern")
}

/// Prints the sections for what cargo-about wrote to `found`.
pub fn run(ws: &Workspace, found: &str) -> Result<String> {
    let read = |path: &Path| {
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
    };
    let about: About = serde_json::from_str(&read(Path::new(found))?).context("parsing it")?;
    let holders = toml::from_str(&read(&ws.root.join(HOLDERS))?).context(HOLDERS)?;
    let libraries = about
        .crates
        .into_iter()
        .map(|listed| {
            let dir = listed.package.manifest_path.parent();
            let files = shipped(dir.context("a manifest without a folder")?)?;
            Ok(Library { listed, files })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut page = libraries_html(&about.licenses, &libraries, &holders)?;
    let std = sysroot(&ws.root)?.join("share/doc/rust/COPYRIGHT-library.html");
    page.push_str(&standard_library(&read(&std)?)?);
    Ok(page)
}

fn sysroot(root: &Path) -> Result<PathBuf> {
    let out = Command::new("rustc")
        .args(["--print", "sysroot"])
        .current_dir(root)
        .output()
        .context("running rustc")?;
    if !out.status.success() {
        bail!("rustc --print sysroot failed");
    }
    Ok(PathBuf::from(String::from_utf8(out.stdout)?.trim()))
}

/// The licence and notice files in `dir`, without those of its tests.
fn shipped(dir: &Path) -> Result<Vec<Shipped>> {
    let mut found = Vec::new();
    let mut open = vec![dir.to_owned()];
    while let Some(folder) = open.pop() {
        for entry in std::fs::read_dir(&folder).with_context(|| folder.display().to_string())? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                let skipped = matches!(
                    name.as_str(),
                    "test" | "tests" | "examples" | "benches" | "target"
                );
                if !skipped && !name.ends_with("-tests") {
                    open.push(path);
                }
            } else if is_text(&path) && LICENCE_FILE.is_match(&name) {
                let bytes = std::fs::read(&path)?;
                found.push(Shipped {
                    path: path.strip_prefix(dir)?.to_string_lossy().replace('\\', "/"),
                    text: String::from_utf8_lossy(&bytes).into_owned(),
                });
            }
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

/// Whether a file with this ending can be a text to quote.
fn is_text(path: &Path) -> bool {
    let ending = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    !matches!(
        ending.to_ascii_lowercase().as_str(),
        "rs" | "c" | "cc" | "cpp" | "h" | "py" | "svg" | "patch" | "toml" | "json" | "spdx"
    )
}

fn libraries_html(
    licences: &[Licence],
    libraries: &[Library],
    holders: &BTreeMap<String, String>,
) -> Result<String> {
    let by_id: HashMap<_, _> = libraries
        .iter()
        .map(|l| {
            let id = &l.listed.package.id;
            ((id.name.as_str(), id.version.as_str()), l)
        })
        .collect();
    // One text often differs between libraries in its line breaks only.
    let mut texts: Vec<(&Licence, Vec<String>)> = Vec::new();
    let mut places: HashMap<_, usize> = HashMap::new();
    for licence in licences {
        let next = texts.len();
        let place = *places
            .entry((&licence.name, words(&licence.text)))
            .or_insert(next);
        if place == next {
            texts.push((licence, Vec::new()));
        }
        for User { package } in &licence.used_by {
            let library = by_id
                .get(&(package.name.as_str(), package.version.as_str()))
                .with_context(|| format!("{} is not in the list of crates", package.name))?;
            texts[place].1.push(link(&library.listed.package));
        }
    }
    let mut page = String::new();
    for (licence, users) in &texts {
        section(&mut page, &licence.name, users, &licence.text);
    }
    quote(&mut page, licences, libraries);
    name_holders(&mut page, licences, libraries, holders)?;
    Ok(page)
}

/// The libraries of the licence texts that `which` picks.
fn users(licences: &[Licence], which: impl Fn(&Licence) -> bool) -> BTreeSet<&Id> {
    licences
        .iter()
        .filter(|l| which(l))
        .flat_map(|l| l.used_by.iter().map(|u| &u.package))
        .collect()
}

/// Adds the texts that libraries ship and the page does not have yet.
fn quote(page: &mut String, licences: &[Licence], libraries: &[Library]) {
    let blank = users(licences, |l| BLANK.is_match(&l.text));
    let form = users(licences, |l| l.source_path.is_none());
    let printed: Vec<String> = licences.iter().map(|l| words(&l.text)).collect();
    let mut texts: BTreeMap<String, (&str, BTreeSet<&Id>, Vec<String>)> = BTreeMap::new();
    for library in libraries {
        let package = &library.listed.package;
        // Of a library with a choice of licences, only the picked one counts.
        let choice = library.listed.license.contains(" OR ");
        let all = blank.contains(&package.id) || (form.contains(&package.id) && !choice);
        for file in &library.files {
            let nested = file.path.contains('/');
            let words = words(&file.text);
            let wanted = all || nested || NOTICE_FILE.is_match(&file.path);
            if wanted && !printed.iter().any(|p| p.contains(&words)) {
                let (_, ids, by) = texts
                    .entry(words)
                    .or_insert_with(|| (&file.text, BTreeSet::new(), Vec::new()));
                ids.insert(&package.id);
                by.push(format!("{}: {}", link(package), escape(&file.path)));
            }
        }
    }
    for (text, ids, by) in texts.values() {
        let names: Vec<_> = ids.iter().map(|id| id.name.as_str()).collect();
        section(page, &format!("Notices of {}", names.join(", ")), by, text);
    }
}

/// Adds who holds the copyright where the printed licence leaves it blank and
/// the library ships nothing that says it.
fn name_holders(
    page: &mut String,
    licences: &[Licence],
    libraries: &[Library],
    holders: &BTreeMap<String, String>,
) -> Result<()> {
    let blank = users(licences, |l| BLANK.is_match(&l.text));
    let mut rows = Vec::new();
    let mut unnamed = Vec::new();
    let mut unused: BTreeSet<&str> = holders.keys().map(String::as_str).collect();
    for Library { listed, files } in libraries {
        let package = &listed.package;
        let says = |f: &Shipped| !f.path.contains('/') && !BLANK.is_match(&f.text);
        if !blank.contains(&package.id) || files.iter().any(says) {
            continue;
        }
        let holder = if package.authors.is_empty() {
            unused.remove(package.id.name.as_str());
            holders.get(&package.id.name).cloned()
        } else {
            Some(package.authors.join(", "))
        };
        match holder {
            Some(holder) => rows.push(format!(
                "{}: Copyright (c) {}",
                link(package),
                escape(&holder)
            )),
            None => unnamed.push(package.id.name.as_str()),
        }
    }
    if !unnamed.is_empty() {
        bail!("{HOLDERS} has to name who holds the copyright of: {unnamed:?}");
    }
    if !unused.is_empty() {
        bail!("{HOLDERS} has lines that nothing needs: {unused:?}");
    }
    if !rows.is_empty() {
        page.push_str("<section>\n<h2>Who holds the copyright</h2>\n<p>For the libraries whose licence above leaves it blank.</p>\n");
        list(page, &rows);
        page.push_str("</section>\n");
    }
    Ok(())
}

/// Rust's own list for its standard library, with each text once.
fn standard_library(html: &str) -> Result<String> {
    let body = BODY.captures(html).and_then(|c| c.get(1));
    let body = body.context("the standard library's list has no body")?;
    let mut seen: HashMap<String, usize> = HashMap::new();
    let once = PRE.replace_all(body.as_str(), |found: &Captures<'_>| {
        let next = seen.len();
        match seen.get(found[1].trim()) {
            Some(n) => {
                format!("<p><a href=\"#rust-{n}\">The same text as earlier in this part</a></p>")
            }
            None => {
                seen.insert(found[1].trim().to_owned(), next);
                format!("<pre id=\"rust-{next}\">{}</pre>", &found[1])
            }
        }
    });
    Ok(format!("<section>\n{}\n</section>\n", once.trim()))
}

fn section(page: &mut String, title: &str, items: &[String], text: &str) {
    let _ = writeln!(page, "<section>\n<h2>{}</h2>", escape(title));
    list(page, items);
    let _ = writeln!(page, "<pre>{}</pre>\n</section>", escape(text));
}

/// A list of `items`, which are HTML already.
fn list(page: &mut String, items: &[String]) {
    page.push_str("<ul>\n");
    for item in items {
        let _ = writeln!(page, "<li>{item}</li>");
    }
    page.push_str("</ul>\n");
}

fn link(package: &Package) -> String {
    let Id { name, version } = &package.id;
    let page = package
        .repository
        .clone()
        .unwrap_or_else(|| format!("https://crates.io/crates/{name}"));
    let changed = package
        .manifest_path
        .components()
        .any(|part| part.as_os_str() == "patches");
    let note = if changed {
        format!(" (<a href=\"{PATCHES}\">changed for OwnCord</a>)")
    } else {
        String::new()
    };
    format!("<a href=\"{}\">{name} {version}</a>{note}", escape(&page))
}

/// The words of a text, to compare it without its line breaks and signs.
fn words(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORM: &str = "MIT License Copyright (c) <year> <copyright holders> Permission";

    fn library(name: &str, license: &str, authors: &[&str], files: &[(&str, &str)]) -> Library {
        Library {
            listed: Listed {
                package: Package {
                    id: id(name),
                    manifest_path: PathBuf::from(format!("/registry/{name}/Cargo.toml")),
                    repository: None,
                    authors: authors.iter().map(|a| (*a).to_owned()).collect(),
                },
                license: license.to_owned(),
            },
            files: files
                .iter()
                .map(|(path, text)| Shipped {
                    path: (*path).to_owned(),
                    text: (*text).to_owned(),
                })
                .collect(),
        }
    }

    fn id(name: &str) -> Id {
        Id {
            name: name.to_owned(),
            version: "1.0.0".to_owned(),
        }
    }

    /// cargo-about's own form of a licence, for these libraries.
    fn form(text: &str, names: &[&str]) -> Licence {
        Licence {
            name: "A licence".to_owned(),
            text: text.to_owned(),
            source_path: None,
            used_by: names.iter().map(|n| User { package: id(n) }).collect(),
        }
    }

    fn page(licences: &[Licence], libraries: &[Library]) -> Result<String> {
        libraries_html(licences, libraries, &BTreeMap::new())
    }

    #[test]
    fn a_text_that_was_not_matched_is_quoted() {
        let own = library("a", "MIT", &[], &[("LICENSE", "Copyright 2019 <Ann> & co")]);
        let page = page(&[form(FORM, &["a"])], &[own]).unwrap();
        assert!(page.contains("<h2>Notices of a</h2>"), "{page}");
        assert!(
            page.contains("Copyright 2019 &lt;Ann&gt; &amp; co"),
            "{page}"
        );
        assert!(!page.contains("Who holds the copyright"), "{page}");
    }

    #[test]
    fn a_notice_is_quoted_and_a_licence_not_picked_is_not() {
        let files = [("LICENSE-MIT", "the other one"), ("NOTICE", "Made by B")];
        let b = library("b", "MIT OR Apache-2.0", &[], &files);
        let c = library(
            "c",
            "Apache-2.0",
            &[],
            &[("LICENSE-ICONS", "The icons are by C")],
        );
        let page = page(&[form("Apache License", &["b", "c"])], &[b, c]).unwrap();
        assert!(page.contains("Made by B"), "{page}");
        assert!(page.contains("The icons are by C"), "{page}");
        assert!(!page.contains("the other one"), "{page}");
    }

    #[test]
    fn a_text_that_is_there_already_is_not_repeated() {
        let d = library(
            "d",
            "Apache-2.0",
            &[],
            &[("LICENSE", "  apache\n license ")],
        );
        let page = page(&[form("The Apache License, 2.0", &["d"])], &[d]).unwrap();
        assert!(!page.contains("Notices of"), "{page}");
    }

    #[test]
    fn libraries_with_the_same_words_share_a_text() {
        let both = [library("d", "MIT", &[], &[]), library("e", "MIT", &[], &[])];
        let licences = [
            form("The MIT licence", &["d"]),
            form("The  MIT\nlicence", &["e"]),
        ];
        let page = page(&licences, &both).unwrap();
        assert_eq!(page.matches("<pre>").count(), 1, "{page}");
        assert!(page.contains(">d 1.0.0<") && page.contains(">e 1.0.0<"));
    }

    #[test]
    fn a_blank_gets_a_name_or_is_refused() {
        let licences = [form(FORM, &["e"])];
        let named = library("e", "MIT", &["Eve <eve@example.org>"], &[]);
        let html = page(&licences, &[named]).unwrap();
        assert!(
            html.contains("e 1.0.0</a>: Copyright (c) Eve &lt;eve@example.org&gt;"),
            "{html}"
        );

        let nobody = [library("e", "MIT", &[], &[])];
        let err = page(&licences, &nobody).unwrap_err().to_string();
        assert!(err.contains("\"e\""), "{err}");
        let holders = BTreeMap::from([("e".to_owned(), "2020 Eve".to_owned())]);
        let html = libraries_html(&licences, &nobody, &holders).unwrap();
        assert!(html.contains("Copyright (c) 2020 Eve"), "{html}");

        let holders = BTreeMap::from([("gone".to_owned(), "2020 Eve".to_owned())]);
        let named = [library("e", "MIT", &["Eve"], &[])];
        let err = libraries_html(&licences, &named, &holders).unwrap_err();
        assert!(err.to_string().contains("gone"), "{err}");
    }

    #[test]
    fn the_standard_library_has_each_text_once() {
        let html = "<html><body><h3>x</h3><pre>\nMIT</pre><h3>y</h3><pre>MIT\n</pre></body></html>";
        let part = standard_library(html).unwrap();
        assert_eq!(part.matches("MIT").count(), 1, "{part}");
        assert!(part.contains("<h3>y</h3><p><a href=\"#rust-0\">"), "{part}");
        assert!(standard_library("<p>nothing</p>").is_err());
    }

    #[test]
    fn a_patched_library_says_so() {
        let mut patched = library("f", "MIT", &[], &[]).listed.package;
        assert!(!link(&patched).contains("changed for OwnCord"));
        patched.manifest_path = PathBuf::from("/repo/patches/f-1.0.0/Cargo.toml");
        assert!(link(&patched).contains("changed for OwnCord"));
    }

    #[test]
    fn licence_files_are_found_by_name_and_not_among_tests() {
        let dir = std::env::temp_dir().join(format!("owncord-notices-{}", std::process::id()));
        for file in [
            "LICENSE-MIT",
            "COPYING",
            "src/license.rs",
            "src/deep/NOTICE",
            "tests/fonts/LICENSE.txt",
            "README.md",
        ] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "text").unwrap();
        }
        let found = shipped(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let paths: Vec<_> = found.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["COPYING", "LICENSE-MIT", "src/deep/NOTICE"]);
    }
}
