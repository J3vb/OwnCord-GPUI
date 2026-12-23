//! `check-patches`: the upstream crates we ship patched (decision D-70) stay
//! honest. Every crate in `patches/patches.toml` is in the root `Cargo.toml`
//! `[patch.crates-io]` at its vendored path, `Cargo.lock` resolves it from
//! that path (no `[[patch.unused]]`), its licence matches, and every file its
//! `.patch` touches starts with a change notice. `patches/verify.sh` checks
//! the vendored trees against the upstream `.crate` files (needs network).

use anyhow::{Context, Result};

use crate::workspace::Workspace;

/// First line of the change notice every modified upstream file carries.
pub const NOTICE: &str = "// Modified for OwnCord-GPUI";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchedCrate {
    pub name: String,
    pub version: String,
    pub licence: String,
}

impl PatchedCrate {
    pub fn dir(&self) -> String {
        format!("patches/{}-{}", self.name, self.version)
    }
}

pub fn parse_manifest(text: &str) -> Result<Vec<PatchedCrate>> {
    let table: toml::Table = toml::from_str(text).context("parsing patches/patches.toml")?;
    let mut crates = Vec::new();
    for entry in table
        .get("crate")
        .and_then(|c| c.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let field = |key: &str| -> Result<String> {
            entry
                .get(key)
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .with_context(|| format!("patches.toml: a [[crate]] lacks `{key}`"))
        };
        let sha = field("sha256")?;
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            anyhow::bail!("patches.toml: `{}` has a malformed sha256", field("name")?);
        }
        crates.push(PatchedCrate {
            name: field("name")?,
            version: field("version")?,
            licence: field("licence")?,
        });
    }
    Ok(crates)
}

/// `[patch.crates-io]` of the root manifest must list exactly the crates.
pub fn check_root_manifest(crates: &[PatchedCrate], cargo_toml: &str) -> Result<Vec<String>> {
    let table: toml::Table = toml::from_str(cargo_toml).context("parsing Cargo.toml")?;
    let patch = table
        .get("patch")
        .and_then(|p| p.get("crates-io"))
        .and_then(|p| p.as_table())
        .cloned()
        .unwrap_or_default();
    let mut problems = Vec::new();
    for c in crates {
        match patch
            .get(&c.name)
            .and_then(|e| e.get("path"))
            .and_then(|p| p.as_str())
        {
            Some(path) if path == c.dir() => {}
            Some(path) => problems.push(format!(
                "Cargo.toml patches `{}` from `{path}`, expected `{}`",
                c.name,
                c.dir()
            )),
            None => problems.push(format!(
                "Cargo.toml [patch.crates-io] lacks `{}` (listed in patches/patches.toml)",
                c.name
            )),
        }
    }
    for name in patch.keys() {
        if !crates.iter().any(|c| &c.name == name) {
            problems.push(format!(
                "Cargo.toml patches `{name}`, which patches/patches.toml does not list"
            ));
        }
    }
    Ok(problems)
}

/// The probe's `[patch.crates-io]` must point at the same directories,
/// one level further up (`../../patches/...`).
pub fn check_probe_manifest(crates: &[PatchedCrate], cargo_toml: &str) -> Result<Vec<String>> {
    let text = cargo_toml.replace("\"../../patches/", "\"patches/");
    check_root_manifest(crates, &text)
}

/// The patched crates a lock file mentions at all, in any version.
pub fn used_by(crates: &[PatchedCrate], cargo_lock: &str) -> Result<Vec<PatchedCrate>> {
    let table: toml::Table = toml::from_str(cargo_lock).context("parsing Cargo.lock")?;
    let packages = table
        .get("package")
        .and_then(|p| p.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    Ok(crates
        .iter()
        .filter(|c| {
            packages
                .iter()
                .any(|p| p.get("name").and_then(|n| n.as_str()) == Some(c.name.as_str()))
        })
        .cloned()
        .collect())
}

/// The lock file must resolve every patched crate from its path.
pub fn check_lock(crates: &[PatchedCrate], cargo_lock: &str) -> Result<Vec<String>> {
    let table: toml::Table = toml::from_str(cargo_lock).context("parsing Cargo.lock")?;
    let mut problems = Vec::new();
    if let Some(unused) = table
        .get("patch")
        .and_then(|p| p.get("unused"))
        .and_then(|u| u.as_array())
    {
        for u in unused {
            let name = u.get("name").and_then(|n| n.as_str()).unwrap_or("?");
            problems.push(format!(
                "Cargo.lock: the patch for `{name}` is unused (version no longer matches?)"
            ));
        }
    }
    let packages = table
        .get("package")
        .and_then(|p| p.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    for c in crates {
        let found = packages.iter().any(|p| {
            p.get("name").and_then(|n| n.as_str()) == Some(c.name.as_str())
                && p.get("version").and_then(|v| v.as_str()) == Some(c.version.as_str())
                && p.get("source").is_none()
        });
        if !found {
            problems.push(format!(
                "Cargo.lock does not resolve `{} {}` from {}",
                c.name,
                c.version,
                c.dir()
            ));
        }
    }
    Ok(problems)
}

/// Files a unified diff changes, relative to the crate root (`+++ b/<dir>/<file>`).
pub fn patched_files(patch: &str) -> Vec<String> {
    patch
        .lines()
        .filter_map(|l| l.strip_prefix("+++ b/"))
        .filter_map(|p| p.split_once('/').map(|(_, rest)| rest.to_owned()))
        .collect()
}

pub fn run(ws: &Workspace) -> Result<Vec<String>> {
    let read = |rel: &str| -> Result<String> {
        std::fs::read_to_string(ws.path(rel)).with_context(|| format!("reading {rel}"))
    };
    let crates = parse_manifest(&read("patches/patches.toml")?)?;
    let mut problems = check_root_manifest(&crates, &read("Cargo.toml")?)?;
    problems.extend(check_lock(&crates, &read("Cargo.lock")?)?);
    // The IME probe builds against the same patches with its own lock file;
    // it has no voice.
    let probe_lock = read("probes/ime/Cargo.lock")?;
    let probe_crates = used_by(&crates, &probe_lock)?;
    problems.extend(
        check_probe_manifest(&probe_crates, &read("probes/ime/Cargo.toml")?)?
            .into_iter()
            .map(|p| format!("probes/ime: {p}")),
    );
    problems.extend(
        check_lock(&probe_crates, &probe_lock)?
            .into_iter()
            .map(|p| format!("probes/ime: {p}")),
    );
    for c in &crates {
        let manifest: toml::Table = toml::from_str(&read(&format!("{}/Cargo.toml", c.dir()))?)
            .with_context(|| format!("parsing {}/Cargo.toml", c.dir()))?;
        let licence = manifest
            .get("package")
            .and_then(|p| p.get("license"))
            .and_then(|l| l.as_str());
        if licence != Some(c.licence.as_str()) {
            problems.push(format!(
                "{}: licence is {licence:?}, patches.toml says `{}`",
                c.dir(),
                c.licence
            ));
        }
        let patch = read(&format!("{}.patch", c.dir()))?;
        let files = patched_files(&patch);
        if files.is_empty() {
            problems.push(format!("{}.patch changes nothing", c.dir()));
        }
        for file in files {
            let rel = format!("{}/{file}", c.dir());
            if file.ends_with(".rs") && !read(&rel)?.starts_with(NOTICE) {
                problems.push(format!("{rel} lacks the change notice `{NOTICE}`"));
            }
        }
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "661f1ddbc3dd778f083f4bdffc931dfc13ad02c6d4c1b6b434c4b85dbcf12f51";

    fn one() -> Vec<PatchedCrate> {
        vec![PatchedCrate {
            name: "gpui_platform_linux".into(),
            version: "0.3.0".into(),
            licence: "Apache-2.0".into(),
        }]
    }

    #[test]
    fn manifest_parses_and_rejects_a_bad_hash() {
        let ok = format!(
            "[[crate]]\nname = \"gpui_platform_linux\"\nversion = \"0.3.0\"\nsha256 = \"{SHA}\"\nlicence = \"Apache-2.0\"\n"
        );
        assert_eq!(parse_manifest(&ok).unwrap(), one());
        assert!(parse_manifest(&ok.replace(SHA, "abc")).is_err());
    }

    #[test]
    fn root_manifest_must_match() {
        let good = "[patch.crates-io]\ngpui_platform_linux = { path = \"patches/gpui_platform_linux-0.3.0\" }\n";
        assert!(check_root_manifest(&one(), good).unwrap().is_empty());
        let stale = good.replace("0.3.0", "0.2.0");
        assert_eq!(check_root_manifest(&one(), &stale).unwrap().len(), 1);
        let extra = format!("{good}gpui = {{ path = \"x\" }}\n");
        assert_eq!(check_root_manifest(&one(), &extra).unwrap().len(), 1);
        assert_eq!(check_root_manifest(&one(), "").unwrap().len(), 1);
    }

    // Edge case: upstream bumps the version, cargo silently stops using the
    // patch and records it as unused.
    #[test]
    fn an_unused_patch_fails() {
        let lock = "version = 4\n\n[[package]]\nname = \"gpui_platform_linux\"\nversion = \"0.3.1\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n[[patch.unused]]\nname = \"gpui_platform_linux\"\nversion = \"0.3.0\"\n";
        let problems = check_lock(&one(), lock).unwrap();
        assert_eq!(problems.len(), 2, "{problems:?}");
    }

    #[test]
    fn a_path_resolved_crate_passes() {
        let lock =
            "version = 4\n\n[[package]]\nname = \"gpui_platform_linux\"\nversion = \"0.3.0\"\n";
        assert!(check_lock(&one(), lock).unwrap().is_empty());
    }

    #[test]
    fn a_lock_without_the_crate_does_not_use_it() {
        let other = "version = 4\n\n[[package]]\nname = \"gpui\"\nversion = \"0.3.0\"\n";
        assert!(used_by(&one(), other).unwrap().is_empty());
        // Another version still counts, so that a stale patch is reported.
        let newer = other.replace("\"gpui\"", "\"gpui_platform_linux\"");
        assert_eq!(used_by(&one(), &newer).unwrap(), one());
    }

    #[test]
    fn patched_files_come_from_the_new_side() {
        let patch = "diff -ruN a/c-1/src/x.rs b/c-1/src/x.rs\n--- a/c-1/src/x.rs\n+++ b/c-1/src/x.rs\n@@ -1 +1 @@\n-a\n+b\n";
        assert_eq!(patched_files(patch), vec!["src/x.rs".to_owned()]);
    }

    #[test]
    fn real_files_are_consistent() {
        let dir = env!("CARGO_MANIFEST_DIR");
        let read = |rel: &str| std::fs::read_to_string(format!("{dir}/../{rel}")).unwrap();
        let crates = parse_manifest(&read("patches/patches.toml")).unwrap();
        assert!(!crates.is_empty());
        assert_eq!(
            check_root_manifest(&crates, &read("Cargo.toml")).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            check_lock(&crates, &read("Cargo.lock")).unwrap(),
            Vec::<String>::new()
        );
    }
}
