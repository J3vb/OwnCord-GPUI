//! `check-deps`: dependency edges (section 2.4 item 1) and a single gpui
//! version equal to the one gpui-kit pins.

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::workspace::{DepKind, Member, Workspace, cargo};

#[derive(Debug, Deserialize)]
pub struct Layers {
    pub layers: BTreeMap<String, Vec<String>>,
    pub dev_crates: DevCrates,
    pub third_party: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Deserialize)]
pub struct DevCrates {
    pub names: Vec<String>,
}

/// `pattern` is an exact name or a `prefix-*` glob.
fn matches(pattern: &str, name: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => pattern == name,
    }
}

impl Layers {
    fn allowed_for(&self, member: &str) -> Option<&Vec<String>> {
        self.layers.get(member).or_else(|| {
            self.layers
                .iter()
                .find(|(k, _)| k.ends_with('*') && matches(k, member))
                .map(|(_, v)| v)
        })
    }

    fn is_dev_crate(&self, name: &str) -> bool {
        self.dev_crates.names.iter().any(|n| n == name)
    }
}

/// Checks every member's declared dependencies against the tables.
pub fn check_edges(members: &[Member], layers: &Layers) -> Vec<String> {
    let names: BTreeSet<&str> = members.iter().map(|m| m.name.as_str()).collect();
    let mut problems = Vec::new();
    for member in members {
        let Some(allowed) = layers.allowed_for(&member.name) else {
            problems.push(format!(
                "{} is not listed in xtask/layers.toml",
                member.name
            ));
            continue;
        };
        let member_is_dev = layers.is_dev_crate(&member.name);
        for dep in &member.deps {
            let allowed_here = allowed.iter().any(|p| matches(p, &dep.name));
            if names.contains(dep.name.as_str()) {
                let target_is_dev = layers.is_dev_crate(&dep.name);
                let ok = match dep.kind {
                    DepKind::Dev => allowed_here || target_is_dev,
                    DepKind::Normal | DepKind::Build if target_is_dev && !member_is_dev => false,
                    DepKind::Normal | DepKind::Build => allowed_here,
                };
                if !ok {
                    let how = if target_is_dev && !member_is_dev {
                        " (dev crates are dev-dependencies only)"
                    } else {
                        ""
                    };
                    problems.push(format!(
                        "{} -> {} ({:?}) is not an allowed edge{how}",
                        member.name, dep.name, dep.kind
                    ));
                }
            }
            if let Some(owners) = layers.third_party.get(&dep.name)
                && !owners.iter().any(|p| matches(p, &member.name))
            {
                problems.push(format!(
                    "{} may not depend on {} (allowed only in: {})",
                    member.name,
                    dep.name,
                    owners.join(", ")
                ));
            }
        }
    }
    problems
}

/// What `cargo tree -i gpui` found.
#[derive(Debug, PartialEq, Eq)]
pub enum GpuiTree {
    /// gpui is not in the dependency graph.
    Absent,
    /// Exactly these versions resolved.
    Versions(BTreeSet<String>),
}

/// Interprets the exit status and output of
/// `cargo tree -i gpui --depth 0 --prefix none`.
pub fn parse_gpui_tree(success: bool, stdout: &str, stderr: &str) -> Result<GpuiTree> {
    if !success {
        if stderr.contains("did not match any packages") {
            return Ok(GpuiTree::Absent);
        }
        if stderr.contains("multiple `gpui` packages") || stderr.contains("is ambiguous") {
            let versions = stderr
                .split_whitespace()
                .filter_map(|w| {
                    // `gpui@0.3.0` or `registry+...#gpui@0.3.0`.
                    let spec = w.rsplit('#').next().unwrap_or(w);
                    spec.strip_prefix("gpui@").map(|v| {
                        v.trim_end_matches(|c: char| !c.is_ascii_alphanumeric())
                            .to_owned()
                    })
                })
                .collect::<BTreeSet<_>>();
            return Ok(GpuiTree::Versions(if versions.is_empty() {
                BTreeSet::from(["<several>".to_owned(), "<unknown>".to_owned()])
            } else {
                versions
            }));
        }
        bail!("cargo tree -i gpui failed: {}", stderr.trim());
    }
    let versions: BTreeSet<String> = stdout
        .lines()
        .filter_map(|l| {
            let mut parts = l.split_whitespace();
            (parts.next() == Some("gpui"))
                .then(|| parts.next())
                .flatten()
        })
        .map(|v| v.trim_start_matches('v').to_owned())
        .collect();
    Ok(if versions.is_empty() {
        GpuiTree::Absent
    } else {
        GpuiTree::Versions(versions)
    })
}

/// One gpui version, and it equals the exact pins we and gpui-kit declare.
pub fn check_gpui(
    tree: &GpuiTree,
    workspace_pin: Option<&str>,
    kit_pin: Option<&str>,
) -> Vec<String> {
    let mut problems = Vec::new();
    for (who, pin) in [("workspace", workspace_pin), ("gpui-kit", kit_pin)] {
        if let Some(p) = pin
            && !p.starts_with('=')
        {
            problems.push(format!(
                "{who} gpui requirement `{p}` is not an exact `=x.y.z` pin"
            ));
        }
    }
    let ws = workspace_pin.map(|p| p.trim_start_matches('='));
    let kit = kit_pin.map(|p| p.trim_start_matches('='));
    if let (Some(a), Some(b)) = (ws, kit)
        && a != b
    {
        problems.push(format!("workspace pins gpui {a} but gpui-kit pins {b}"));
    }
    if let GpuiTree::Versions(versions) = tree {
        if versions.len() != 1 {
            problems.push(format!(
                "cargo tree -i gpui resolves {} versions: {versions:?}",
                versions.len()
            ));
        }
        for expected in [ws, kit].into_iter().flatten() {
            if !versions.contains(expected) {
                problems.push(format!(
                    "resolved gpui {versions:?} differs from the pin {expected}"
                ));
            }
        }
    }
    problems
}

#[derive(Deserialize)]
struct FullMetadata {
    packages: Vec<FullPackage>,
}

#[derive(Deserialize)]
struct FullPackage {
    name: String,
    dependencies: Vec<FullDep>,
}

#[derive(Deserialize)]
struct FullDep {
    name: String,
    req: String,
}

pub fn run(ws: &Workspace) -> Result<Vec<String>> {
    let text = std::fs::read_to_string(ws.path("xtask/layers.toml"))
        .context("reading xtask/layers.toml")?;
    let layers: Layers = toml::from_str(&text).context("parsing xtask/layers.toml")?;
    let mut problems = check_edges(&ws.members, &layers);

    let out = Command::new(cargo())
        .args([
            "tree",
            "--workspace",
            "--target",
            "all",
            "-e",
            "normal,build,dev",
            "-i",
            "gpui",
            "--depth",
            "0",
            "--prefix",
            "none",
        ])
        .current_dir(&ws.root)
        .output()
        .context("running cargo tree")?;
    let tree = parse_gpui_tree(
        out.status.success(),
        &String::from_utf8_lossy(&out.stdout),
        &String::from_utf8_lossy(&out.stderr),
    )?;

    let manifest: toml::Table = toml::from_str(&std::fs::read_to_string(ws.path("Cargo.toml"))?)?;
    let workspace_pin = manifest
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(|d| d.get("gpui"))
        .and_then(|g| {
            g.as_str()
                .or_else(|| g.get("version").and_then(|v| v.as_str()))
        })
        .map(str::to_owned);

    let kit_pin = if tree == GpuiTree::Absent {
        None
    } else {
        let out = Command::new(cargo())
            .args(["metadata", "--format-version", "1", "--locked"])
            .current_dir(&ws.root)
            .output()
            .context("running cargo metadata")?;
        let meta: FullMetadata =
            serde_json::from_slice(&out.stdout).context("parsing cargo metadata")?;
        meta.packages
            .iter()
            .filter(|p| p.name == "gpui-kit")
            .flat_map(|p| p.dependencies.iter())
            .find(|d| d.name == "gpui")
            .map(|d| d.req.clone())
    };
    problems.extend(check_gpui(
        &tree,
        workspace_pin.as_deref(),
        kit_pin.as_deref(),
    ));
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Dep;

    fn layers() -> Layers {
        toml::from_str(
            r#"
            [layers]
            "owncord-proto" = []
            "owncord-core" = ["owncord-proto"]
            "owncord-ui" = []
            "feat-*" = ["owncord-ui"]
            "owncord-testutil" = ["owncord-proto"]
            [dev_crates]
            names = ["owncord-testutil"]
            [third_party]
            "gpui" = ["owncord-ui", "feat-*"]
            "#,
        )
        .unwrap()
    }

    fn member(name: &str, deps: &[(&str, DepKind)]) -> Member {
        Member {
            name: name.into(),
            dir: String::new(),
            deps: deps
                .iter()
                .map(|(n, k)| Dep {
                    name: (*n).into(),
                    kind: *k,
                })
                .collect(),
        }
    }

    fn all(extra: Member) -> Vec<Member> {
        vec![
            member("owncord-proto", &[]),
            member("owncord-ui", &[("gpui", DepKind::Normal)]),
            member("owncord-testutil", &[("owncord-proto", DepKind::Normal)]),
            extra,
        ]
    }

    #[test]
    fn allowed_edges_pass() {
        let ws = all(member(
            "owncord-core",
            &[
                ("owncord-proto", DepKind::Normal),
                ("owncord-testutil", DepKind::Dev),
                ("serde", DepKind::Normal),
            ],
        ));
        assert_eq!(check_edges(&ws, &layers()), Vec::<String>::new());
        let feat = all(member(
            "feat-chat",
            &[("owncord-ui", DepKind::Normal), ("gpui", DepKind::Normal)],
        ));
        assert_eq!(check_edges(&feat, &layers()), Vec::<String>::new());
    }

    #[test]
    fn upward_edge_fails() {
        let ws = all(member("owncord-core", &[("owncord-ui", DepKind::Normal)]));
        let problems = check_edges(&ws, &layers());
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("owncord-core -> owncord-ui"));
    }

    // Edge case: a dev crate slipping in as a normal dependency.
    #[test]
    fn dev_crate_as_normal_dependency_fails() {
        let ws = all(member(
            "owncord-core",
            &[("owncord-testutil", DepKind::Normal)],
        ));
        let problems = check_edges(&ws, &layers());
        assert!(
            problems.iter().any(|p| p.contains("dev-dependencies only")),
            "{problems:?}"
        );
    }

    // Edge case: GPUI reaching a crates/ crate, even as a dev-dependency.
    #[test]
    fn gpui_outside_app_crates_fails() {
        let ws = all(member("owncord-core", &[("gpui", DepKind::Dev)]));
        let problems = check_edges(&ws, &layers());
        assert!(
            problems
                .iter()
                .any(|p| p.contains("owncord-core may not depend on gpui")),
            "{problems:?}"
        );
    }

    #[test]
    fn unlisted_member_fails() {
        let ws = all(member("owncord-mystery", &[]));
        assert!(check_edges(&ws, &layers())[0].contains("not listed"));
    }

    #[test]
    fn real_layers_file_parses_and_lists_every_crate_of_the_layout() {
        let text =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/layers.toml")).unwrap();
        let layers: Layers = toml::from_str(&text).unwrap();
        for name in [
            "owncord-proto",
            "owncord-core",
            "owncord-client",
            "owncord-app",
            "owncord-ui",
            "feat-*",
        ] {
            assert!(layers.layers.contains_key(name), "{name}");
        }
        assert_eq!(
            layers.third_party["gpui-kit"],
            vec!["owncord-ui".to_owned()]
        );
    }

    #[test]
    fn gpui_tree_parsing() {
        assert_eq!(
            parse_gpui_tree(
                false,
                "",
                "error: package ID specification `gpui` did not match any packages"
            )
            .unwrap(),
            GpuiTree::Absent
        );
        assert_eq!(
            parse_gpui_tree(true, "gpui v0.3.0\n", "").unwrap(),
            GpuiTree::Versions(BTreeSet::from(["0.3.0".to_owned()]))
        );
        let two = parse_gpui_tree(
            false,
            "",
            "error: There are multiple `gpui` packages in your project, and the specification `gpui` is ambiguous.\nPlease re-run this command with one of the following specifications:\n  gpui@0.2.2\n  registry+https://github.com/rust-lang/crates.io-index#gpui@0.3.0",
        )
        .unwrap();
        assert_eq!(
            two,
            GpuiTree::Versions(BTreeSet::from(["0.2.2".to_owned(), "0.3.0".to_owned()]))
        );
        assert!(parse_gpui_tree(false, "", "error: failed to load manifest").is_err());
    }

    #[test]
    fn gpui_version_rules() {
        let one = GpuiTree::Versions(BTreeSet::from(["0.3.0".to_owned()]));
        assert!(check_gpui(&one, Some("=0.3.0"), Some("=0.3.0")).is_empty());
        assert!(check_gpui(&GpuiTree::Absent, Some("=0.3.0"), None).is_empty());
        assert!(
            !check_gpui(&GpuiTree::Absent, Some("0.3"), None).is_empty(),
            "loose pin"
        );
        assert!(
            !check_gpui(&one, Some("=0.3.0"), Some("=0.3.1")).is_empty(),
            "kit disagrees"
        );
        let two = GpuiTree::Versions(BTreeSet::from(["0.2.2".to_owned(), "0.3.0".to_owned()]));
        assert!(
            !check_gpui(&two, Some("=0.3.0"), Some("=0.3.0")).is_empty(),
            "two versions"
        );
    }
}
