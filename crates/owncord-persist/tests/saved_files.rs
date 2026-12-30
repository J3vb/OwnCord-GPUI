//! Every saved file keeps its format (D-553): `fixtures/saved/<document>` has
//! an example of each version, and this build reads it and writes the same
//! back. A renamed field would otherwise lose what a user saved with every
//! other test green, because those write and read with the same code.
//!
//! A field that arrives later gets an example of its own next to the old one
//! (`v1-<field>.json`). The examples of a release are never edited.

#![expect(clippy::unwrap_used, clippy::panic, reason = "tests")]

use std::path::{Path, PathBuf};

use owncord_persist::{
    DocFile, Document, GamesFile, IdentityPinFile, ImportStateFile, LayoutFile, NotifyChoicesFile,
    PeerVolumeFile, PinFile, PlayersFile, ProfileFile, SettingsFile, SnapshotFile, ThemesFile,
    TrustedSitesFile, UnsentFile, update_state::UpdateStateFile,
};
use serde_json::Value;

/// Reads and writes every example of one document; the problems.
type Check = fn(&Path) -> Vec<String>;

const DOCUMENTS: &[(&str, Check)] = &[
    ("games", check::<GamesFile>),
    ("identity_pins", check::<IdentityPinFile>),
    ("import_state", check::<ImportStateFile>),
    ("layout", check::<LayoutFile>),
    ("notify_choices", check::<NotifyChoicesFile>),
    ("peer_volumes", check::<PeerVolumeFile>),
    ("pins", check::<PinFile>),
    ("players", check::<PlayersFile>),
    ("profiles", check::<ProfileFile>),
    ("settings", check::<SettingsFile>),
    ("snapshot", check::<SnapshotFile>),
    ("themes", check::<ThemesFile>),
    ("trusted_sites", check::<TrustedSitesFile>),
    ("unsent", check::<UnsentFile>),
    ("update_state", check::<UpdateStateFile>),
];

fn in_crate(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

/// The examples of a document with the version each is of.
fn examples(folder: &Path) -> Vec<(u32, String, Vec<u8>)> {
    let version = |name: &str| -> Option<u32> {
        let digits = name.strip_prefix('v')?;
        digits.split(['-', '.']).next()?.parse().ok()
    };
    std::fs::read_dir(folder)
        .unwrap_or_else(|e| panic!("{}: {e}", folder.display()))
        .map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let of = version(&name).unwrap_or_else(|| panic!("{name} is not v<version>.json"));
            (of, name, std::fs::read(&path).unwrap())
        })
        .collect()
}

fn check<T: Document>(folder: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let examples = examples(folder);
    for version in 1..=T::VERSION {
        if !examples.iter().any(|(of, _, _)| *of == version) {
            problems.push(format!("no example of version {version}"));
        }
    }
    let mut keys: Vec<&str> = T::KEYS.to_vec();
    for (of, name, bytes) in examples {
        let before: Value = serde_json::from_slice(&bytes).unwrap();
        let after = DocFile::<T>::decode(Path::new(&name), &bytes).and_then(|doc| doc.encode());
        let after: Value = match after {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap(),
            Err(e) => {
                problems.push(format!("{name}: {e}"));
                continue;
            }
        };
        if of == T::VERSION {
            keys.retain(|key| before.get(*key).is_none());
            if after != before {
                problems.push(format!("{name} comes back as {after:#}"));
            }
        }
    }
    if !keys.is_empty() {
        problems.push(format!("no example with {keys:?}"));
    }
    problems
}

#[test]
fn every_saved_file_reads_back_as_it_was_written() {
    let problems: Vec<String> = DOCUMENTS
        .iter()
        .flat_map(|(name, check)| {
            let folder = in_crate("tests/fixtures/saved").join(name);
            check(&folder)
                .into_iter()
                .map(move |p| format!("{name}: {p}"))
        })
        .collect();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// A field that is left out when it is empty changes nothing in the examples
/// there are: without one of its own nobody sees it go or get another name.
#[test]
fn every_optional_field_has_an_example() {
    let mut missing = Vec::new();
    for (name, _) in DOCUMENTS {
        let examples = examples(&in_crate("tests/fixtures/saved").join(name));
        let code = in_crate("src/documents").join(format!("{name}.rs"));
        let code = std::fs::read_to_string(&code).unwrap();
        for after in code.split("skip_serializing_if").skip(1) {
            let field = after.lines().map(str::trim).find_map(|line| {
                let line = line.strip_prefix("pub ").unwrap_or(line);
                let (field, _) = line.split_once(": ")?;
                field
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b == b'_')
                    .then_some(field)
            });
            let key = format!("\"{}\"", field.unwrap());
            let written = |bytes: &[u8]| String::from_utf8_lossy(bytes).contains(&key);
            if !examples.iter().any(|(_, _, bytes)| written(bytes)) {
                missing.push(format!("{name}: no example with {key}"));
            }
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

#[test]
fn every_document_is_checked() {
    fn count(folder: &Path) -> usize {
        let entries = std::fs::read_dir(folder).unwrap();
        entries
            .map(|entry| entry.unwrap().path())
            .map(|path| match path.extension() {
                _ if path.is_dir() => count(&path),
                Some(ext) if ext == "rs" => {
                    let text = std::fs::read_to_string(&path).unwrap();
                    text.lines()
                        .filter(|line| line.starts_with("impl Document for "))
                        .count()
                }
                _ => 0,
            })
            .sum()
    }
    assert_eq!(count(&in_crate("src")), DOCUMENTS.len());
}

// Edge case: a field that got another name comes back under the new one and
// is empty, which is what this test is for.
#[test]
fn a_renamed_field_is_noticed() {
    let folder = tempfile::tempdir().unwrap();
    let text = r#"{ "version": 1, "websites": ["example.org"] }"#;
    std::fs::write(folder.path().join("v1.json"), text).unwrap();
    let problems = check::<TrustedSitesFile>(folder.path());
    assert_eq!(problems.len(), 2, "{problems:?}");
}
