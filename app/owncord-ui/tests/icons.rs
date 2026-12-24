//! Every icon the app names is bundled.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::disallowed_methods,
    reason = "G-071: integration-test helpers are not #[test] fns; reads the sources"
)]

use std::collections::BTreeSet;
use std::path::Path;

use gpui::AssetSource as _;
use owncord_ui::kit::AppAssets;

/// Collects the `X` of each `IconName::X` in the Rust files under `dir`.
fn named(dir: &Path, names: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            named(&path, names);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let source = std::fs::read_to_string(&path).unwrap();
            for rest in source.split("IconName::").skip(1) {
                let name: String = (rest.chars())
                    .take_while(char::is_ascii_alphanumeric)
                    .collect();
                if name.starts_with(|c: char| c.is_ascii_uppercase()) {
                    names.insert(name);
                }
            }
        }
    }
}

/// `Volume2` lies in `volume-2.svg`.
fn file(name: &str) -> String {
    let mut out = String::new();
    let mut digit = false;
    for c in name.chars() {
        let new_word = c.is_ascii_uppercase() || (c.is_ascii_digit() && !digit);
        if new_word && !out.is_empty() {
            out.push('-');
        }
        digit = c.is_ascii_digit();
        out.push(c.to_ascii_lowercase());
    }
    format!("icons/{out}.svg")
}

#[test]
fn every_icon_the_app_names_is_bundled() {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut names = BTreeSet::new();
    named(app, &mut names);
    assert!(names.len() > 100, "{} names found", names.len());
    let missing: Vec<_> = (names.iter())
        .filter(|name| !matches!(AppAssets.load(&file(name)), Ok(Some(_))))
        .collect();
    assert_eq!(missing, Vec::<&String>::new());
}
