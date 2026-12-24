//! `check-unsafe`: `unsafe` only in owncord-platform (section 2.4 item 3).
//!
//! Every other member inherits the workspace lints, and `unsafe_code =
//! "forbid"` there is what refuses each form of it, an `allow` too. The
//! platform crate's own lint table must equal the workspace table except for
//! the unsafe-related keys.

use std::collections::BTreeMap;

use anyhow::{Context, Result};

use crate::workspace::Workspace;

pub const UNSAFE_CRATE: &str = "owncord-platform";

/// Lints the platform crate sets beyond the workspace table.
const PLATFORM_EXTRA: &[(&str, &str, &str)] = &[
    ("rust", "unsafe_code", "allow"),
    ("rust", "unsafe_op_in_unsafe_fn", "deny"),
    ("clippy", "undocumented_unsafe_blocks", "deny"),
    ("clippy", "multiple_unsafe_ops_per_block", "deny"),
];

/// Checks one member manifest's `[lints]` table.
pub fn check_manifest(
    member: &str,
    manifest: &toml::Table,
    workspace_lints: &toml::Table,
) -> Vec<String> {
    let lints = manifest.get("lints").and_then(|l| l.as_table());
    if member != UNSAFE_CRATE {
        let inherits = lints
            .and_then(|l| l.get("workspace"))
            .and_then(|w| w.as_bool())
            == Some(true);
        return if inherits {
            Vec::new()
        } else {
            vec![format!(
                "{member}: Cargo.toml must set `[lints] workspace = true`"
            )]
        };
    }
    let Some(lints) = lints else {
        return vec![format!("{member}: Cargo.toml has no [lints] table")];
    };
    let mut problems = Vec::new();
    for group in ["rust", "clippy"] {
        let want = flatten(workspace_lints.get(group));
        let have = flatten(lints.get(group));
        let mut expected = want.clone();
        for (g, name, level) in PLATFORM_EXTRA {
            if *g == group {
                expected.insert((*name).to_owned(), (*level).to_owned());
            }
        }
        if have != expected {
            problems.push(format!(
                "{member}: [lints.{group}] must equal [workspace.lints.{group}] plus the unsafe rules; expected {expected:?}, found {have:?}"
            ));
        }
    }
    problems
}

fn flatten(table: Option<&toml::Value>) -> BTreeMap<String, String> {
    table
        .and_then(|t| t.as_table())
        .map(|t| {
            t.iter()
                .map(|(k, v)| {
                    let level = v
                        .as_str()
                        .or_else(|| v.get("level").and_then(|l| l.as_str()))
                        .unwrap_or("?")
                        .to_owned();
                    (k.clone(), level)
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn run(ws: &Workspace) -> Result<Vec<String>> {
    let root: toml::Table = toml::from_str(&std::fs::read_to_string(ws.path("Cargo.toml"))?)?;
    let workspace_lints = root
        .get("workspace")
        .and_then(|w| w.get("lints"))
        .and_then(|l| l.as_table())
        .cloned()
        .context("root Cargo.toml has no [workspace.lints]")?;
    let mut problems = Vec::new();
    for member in &ws.members {
        let manifest_path = ws.path(&member.dir).join("Cargo.toml");
        let manifest: toml::Table = toml::from_str(&std::fs::read_to_string(&manifest_path)?)
            .with_context(|| format!("parsing {}", manifest_path.display()))?;
        problems.extend(check_manifest(&member.name, &manifest, &workspace_lints));
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws_lints() -> toml::Table {
        toml::from_str(
            r#"
            rust = { unsafe_code = "forbid", missing_docs = "warn" }
            clippy = { unwrap_used = "deny" }
            "#,
        )
        .unwrap()
    }

    #[test]
    fn members_must_inherit_workspace_lints() {
        let ok: toml::Table = toml::from_str("[lints]\nworkspace = true").unwrap();
        assert!(check_manifest("owncord-core", &ok, &ws_lints()).is_empty());
        let missing: toml::Table = toml::from_str("[package]\nname = 'x'").unwrap();
        assert_eq!(
            check_manifest("owncord-core", &missing, &ws_lints()).len(),
            1
        );
    }

    // Edge case: the platform crate's copied lint table drifting from the
    // workspace table (a lint added to one and not the other).
    #[test]
    fn platform_table_must_track_workspace() {
        let good: toml::Table = toml::from_str(
            r#"
            [lints.rust]
            unsafe_code = "allow"
            unsafe_op_in_unsafe_fn = "deny"
            missing_docs = "warn"
            [lints.clippy]
            unwrap_used = "deny"
            undocumented_unsafe_blocks = "deny"
            multiple_unsafe_ops_per_block = "deny"
            "#,
        )
        .unwrap();
        assert!(check_manifest(UNSAFE_CRATE, &good, &ws_lints()).is_empty());
        let mut drifted = good.clone();
        drifted["lints"]["clippy"]
            .as_table_mut()
            .unwrap()
            .remove("unwrap_used");
        assert_eq!(check_manifest(UNSAFE_CRATE, &drifted, &ws_lints()).len(), 1);
    }

    #[test]
    fn real_platform_manifest_matches_real_workspace() {
        let dir = env!("CARGO_MANIFEST_DIR");
        let root: toml::Table =
            toml::from_str(&std::fs::read_to_string(format!("{dir}/../Cargo.toml")).unwrap())
                .unwrap();
        let ws = root["workspace"]["lints"].as_table().unwrap().clone();
        let platform: toml::Table = toml::from_str(
            &std::fs::read_to_string(format!("{dir}/../crates/owncord-platform/Cargo.toml"))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            check_manifest(UNSAFE_CRATE, &platform, &ws),
            Vec::<String>::new()
        );
    }
}
