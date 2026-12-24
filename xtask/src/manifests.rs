//! `check-manifests`: rules about manifests that cargo does not know, and the
//! lists that have to say the same in two files (D-552).
//!
//! - GPUI, LiveKit and what comes with them are pinned exactly;
//! - test features are switched on in `[dev-dependencies]` only;
//! - `owncord-parse` comes from the OwnCord commit the protocol copy is from;
//! - `deny.toml` and the notices allow the same licences;
//! - every workflow on a schedule tells us when it fails.

use std::collections::BTreeSet;

use anyhow::{Context, Result};

use crate::workspace::{DepKind, Member, Workspace};

/// What our own crates call the features only tests may switch on.
const TEST_FEATURES: &[&str] = &["test-support", "fixtures"];
/// Crates that change too much between versions for a range.
const EXACT: &[&str] = &["gpui", "livekit", "libwebrtc", "webrtc-sys"];

const COMMIT: &str = "crates/owncord-proto/schema/OWNCORD_COMMIT";
const WORKFLOWS: &str = ".github/workflows";
const REPORTS_FAILURES: &str = ".github/workflows/scheduled-failures.yml";

/// Test features outside `[dev-dependencies]`, and loose pins.
fn check_deps(members: &[Member], dev_crates: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    for member in members {
        let is_dev = dev_crates.contains(&member.name);
        for dep in &member.deps {
            let test_only = |f: &&String| TEST_FEATURES.contains(&f.as_str());
            if let Some(feature) = dep.features.iter().find(test_only)
                && dep.kind != DepKind::Dev
                && !is_dev
            {
                problems.push(format!(
                    "{}: `{}` has the feature `{feature}` outside [dev-dependencies]",
                    member.name, dep.name
                ));
            }
            let exact = EXACT.iter().any(|name| dep.name.starts_with(name));
            if exact && !dep.requirement.starts_with('=') {
                problems.push(format!(
                    "{}: `{}` is `{}`; pin it exactly (`=x.y.z`)",
                    member.name, dep.name, dep.requirement
                ));
            }
        }
    }
    problems
}

/// The strings of the list at `keys`.
fn strings(file: &toml::Table, keys: &[&str]) -> BTreeSet<String> {
    let mut value = None;
    for key in keys {
        value = match value {
            None => file.get(*key),
            Some(v) => toml::Value::get(v, *key),
        };
    }
    let list = value.and_then(|v| v.as_array());
    list.into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// The licences only one of the two files allows.
fn check_licences(deny: &toml::Table, notices: &toml::Table) -> Vec<String> {
    let mut allowed = strings(deny, &["licenses", "allow"]);
    let exceptions = deny.get("licenses").and_then(|l| l.get("exceptions"));
    for one in exceptions.and_then(|e| e.as_array()).into_iter().flatten() {
        allowed.extend(
            one.as_table()
                .map(|t| strings(t, &["allow"]))
                .unwrap_or_default(),
        );
    }
    let accepted = strings(notices, &["accepted"]);
    allowed
        .symmetric_difference(&accepted)
        .map(|l| {
            format!("licence `{l}` is in only one of deny.toml and packaging/notices/about.toml")
        })
        .collect()
}

/// The name of a workflow that runs on a schedule.
fn scheduled(workflow: &str) -> Option<&str> {
    let on_schedule = workflow
        .lines()
        .any(|line| line.trim_end() == "  schedule:");
    let name = workflow
        .lines()
        .find_map(|line| line.strip_prefix("name: "));
    name.filter(|_| on_schedule).map(str::trim)
}

/// Whether the workflow that reports failures listens to `name`.
fn reported(reporter: &str, name: &str) -> bool {
    reporter
        .lines()
        .filter_map(|line| line.trim().strip_prefix("workflows: ["))
        .flat_map(|list| list.trim_end_matches(']').split(','))
        .any(|listed| listed.trim().trim_matches('"') == name)
}

pub fn run(ws: &Workspace) -> Result<Vec<String>> {
    let text =
        |rel: &str| std::fs::read_to_string(ws.path(rel)).with_context(|| format!("reading {rel}"));
    let table = |rel: &str| -> Result<toml::Table> {
        toml::from_str(&text(rel)?).with_context(|| format!("parsing {rel}"))
    };
    let dev_crates = strings(&table("xtask/layers.toml")?, &["dev_crates", "names"]);
    let mut problems = check_deps(&ws.members, &dev_crates.into_iter().collect::<Vec<_>>());

    let root = table("Cargo.toml")?;
    let parse = ["workspace", "dependencies", "owncord-parse", "rev"];
    let rev = parse[1..]
        .iter()
        .try_fold(root.get(parse[0]).context("no [workspace]")?, |v, key| {
            v.get(key)
        });
    let commit = text(COMMIT)?;
    if rev.and_then(|r| r.as_str()) != Some(commit.trim()) {
        problems.push(format!(
            "owncord-parse in Cargo.toml has another `rev` than {COMMIT}"
        ));
    }

    let notices = table("packaging/notices/about.toml")?;
    problems.extend(check_licences(&table("deny.toml")?, &notices));

    let reporter = text(REPORTS_FAILURES)?;
    for entry in std::fs::read_dir(ws.path(WORKFLOWS)).context("listing the workflows")? {
        let workflow = std::fs::read_to_string(entry?.path())?;
        if let Some(name) = scheduled(&workflow).filter(|name| !reported(&reporter, name)) {
            problems.push(format!(
                "the scheduled workflow `{name}` is not in {REPORTS_FAILURES}"
            ));
        }
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Dep;

    fn member(
        name: &str,
        dep: &str,
        kind: DepKind,
        features: &[&str],
        requirement: &str,
    ) -> Member {
        Member {
            name: name.to_owned(),
            dir: String::new(),
            deps: vec![Dep {
                name: dep.to_owned(),
                kind,
                features: features.iter().map(|f| (*f).to_owned()).collect(),
                requirement: requirement.to_owned(),
            }],
        }
    }

    #[test]
    fn a_test_feature_is_for_dev_dependencies_and_dev_crates() {
        let find = |name, kind| {
            let members = [member(name, "owncord-ui", kind, &["test-support"], "*")];
            check_deps(&members, &["owncord-testserver".to_owned()]).len()
        };
        assert_eq!(find("feat-chat", DepKind::Normal), 1);
        assert_eq!(find("feat-chat", DepKind::Dev), 0);
        assert_eq!(find("owncord-testserver", DepKind::Normal), 0);
    }

    #[test]
    fn gpui_and_livekit_are_pinned_exactly() {
        let find = |dep, requirement| {
            check_deps(&[member("a", dep, DepKind::Normal, &[], requirement)], &[]).len()
        };
        assert_eq!(find("gpui", "=0.3.0"), 0);
        assert_eq!(find("livekit-net", "^0.2.0"), 1);
        assert_eq!(find("serde", "^1"), 0);
    }

    // Edge case: a licence allowed for one crate counts as allowed.
    #[test]
    fn both_files_allow_the_same_licences() {
        let deny =
            "[licenses]\nallow = [\"MIT\"]\nexceptions = [{ allow = [\"X\"], crate = \"c\" }]";
        let deny = toml::from_str(deny).unwrap();
        let notices = |list: &str| toml::from_str(&format!("accepted = {list}")).unwrap();
        assert!(check_licences(&deny, &notices(r#"["MIT", "X"]"#)).is_empty());
        assert_eq!(
            check_licences(&deny, &notices(r#"["MIT", "ISC"]"#)).len(),
            2
        );
    }

    // Edge case: a workflow that only a pull request starts needs no report.
    #[test]
    fn a_scheduled_workflow_is_reported() {
        let nightly = "name: Nightly run\non:\n  schedule:\n    - cron: x\n";
        assert_eq!(scheduled(nightly), Some("Nightly run"));
        assert_eq!(scheduled("name: CI\non:\n  pull_request:\n"), None);
        let reporter = "on:\n  workflow_run:\n    workflows: [CI, Nightly run]\n";
        assert!(reported(reporter, "Nightly run"));
        assert!(!reported(reporter, "Nightly"));
    }
}
