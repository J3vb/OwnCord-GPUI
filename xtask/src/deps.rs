//! `check-deps` (section 2.4 item 1, D-01, D-02):
//!
//! - direct edges between workspace crates stay inside `xtask/layers.toml`;
//! - third-party crates are named only by the crates listed for them;
//! - no `crates/` member reaches gpui, directly or transitively;
//! - `gpui` and `gpui_platform` each resolve to exactly one version, equal to
//!   the workspace pin and to the version gpui-kit pins.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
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

/// `pattern` is an exact name, a `prefix*` glob or a `*suffix` glob.
fn matches(pattern: &str, name: &str) -> bool {
    if let Some(prefix) = pattern.strip_suffix('*') {
        name.starts_with(prefix)
    } else if let Some(suffix) = pattern.strip_prefix('*') {
        name.ends_with(suffix)
    } else {
        pattern == name
    }
}

/// Specificity of a matching pattern: exact beats any glob, a longer glob
/// beats a shorter one.
fn specificity(pattern: &str) -> usize {
    if pattern.contains('*') {
        pattern.len()
    } else {
        usize::MAX
    }
}

/// The most specific key of `table` matching `name`.
fn lookup<'a>(
    table: &'a BTreeMap<String, Vec<String>>,
    name: &str,
) -> Option<(&'a str, &'a Vec<String>)> {
    table
        .iter()
        .filter(|(k, _)| matches(k, name))
        .max_by_key(|(k, _)| specificity(k))
        .map(|(k, v)| (k.as_str(), v))
}

impl Layers {
    fn allowed_for(&self, member: &str) -> Option<&Vec<String>> {
        lookup(&self.layers, member).map(|(_, v)| v)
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
            if names.contains(dep.name.as_str()) {
                let allowed_here = allowed.iter().any(|p| matches(p, &dep.name));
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
                continue;
            }
            if let Some((key, owners)) = lookup(&layers.third_party, &dep.name)
                && !owners.iter().any(|p| matches(p, &member.name))
            {
                problems.push(format!(
                    "{} may not depend on {} (`{key}` is allowed only in: {})",
                    member.name,
                    dep.name,
                    owners.join(", ")
                ));
            }
        }
    }
    problems
}

/// What `cargo tree -i <name> --depth 0` found.
#[derive(Debug, PartialEq, Eq)]
pub enum Tree {
    /// The crate is not in the dependency graph.
    Absent,
    /// Exactly these versions resolved.
    Versions(BTreeSet<String>),
}

/// Interprets the exit status and output of
/// `cargo tree -i <name> --depth 0 --prefix none`.
pub fn parse_tree(name: &str, success: bool, stdout: &str, stderr: &str) -> Result<Tree> {
    let spec = format!("{name}@");
    if !success {
        if stderr.contains("did not match any packages") {
            return Ok(Tree::Absent);
        }
        if stderr.contains("is ambiguous") || stderr.contains("multiple `") {
            let versions = stderr
                .split_whitespace()
                .filter_map(|w| {
                    // `gpui@0.3.0` or `registry+...#gpui@0.3.0`.
                    let spec_text = w.rsplit('#').next().unwrap_or(w);
                    spec_text.strip_prefix(&spec).map(|v| {
                        v.trim_end_matches(|c: char| !c.is_ascii_alphanumeric())
                            .to_owned()
                    })
                })
                .collect::<BTreeSet<_>>();
            return Ok(Tree::Versions(if versions.is_empty() {
                BTreeSet::from(["<several>".to_owned(), "<unknown>".to_owned()])
            } else {
                versions
            }));
        }
        bail!("cargo tree -i {name} failed: {}", stderr.trim());
    }
    let versions: BTreeSet<String> = stdout
        .lines()
        .filter_map(|l| {
            let mut parts = l.split_whitespace();
            (parts.next() == Some(name)).then(|| parts.next()).flatten()
        })
        .map(|v| v.trim_start_matches('v').to_owned())
        .collect();
    Ok(if versions.is_empty() {
        Tree::Absent
    } else {
        Tree::Versions(versions)
    })
}

/// Pins that `check_gpui` compares the resolved graph against.
#[derive(Debug, Default)]
pub struct GpuiPins<'a> {
    /// `[workspace.dependencies] gpui` requirement.
    pub workspace_gpui: Option<&'a str>,
    /// `[workspace.dependencies] gpui_platform` requirement.
    pub workspace_platform: Option<&'a str>,
    /// gpui-kit's own requirement on gpui.
    pub kit_gpui: Option<&'a str>,
    /// gpui-kit's own requirement on gpui_platform.
    pub kit_platform: Option<&'a str>,
}

/// gpui and gpui_platform each resolve to one version, equal to the exact
/// workspace pin and gpui-kit's pins (D-01).
pub fn check_gpui(gpui: &Tree, platform: &Tree, pins: &GpuiPins<'_>) -> Vec<String> {
    let mut problems = Vec::new();
    let declared = [
        ("workspace gpui", pins.workspace_gpui),
        ("workspace gpui_platform", pins.workspace_platform),
        ("gpui-kit gpui", pins.kit_gpui),
        ("gpui-kit gpui_platform", pins.kit_platform),
    ];
    for (who, pin) in declared {
        if let Some(p) = pin
            && !p.starts_with('=')
        {
            problems.push(format!(
                "{who} requirement `{p}` is not an exact `=x.y.z` pin"
            ));
        }
    }
    let in_graph = *gpui != Tree::Absent || *platform != Tree::Absent;
    if in_graph && pins.workspace_gpui.is_none() {
        problems.push(
            "gpui is in the dependency graph but [workspace.dependencies] has no exact gpui pin"
                .to_owned(),
        );
    }
    let expected: BTreeSet<&str> = declared
        .iter()
        .filter_map(|(_, p)| p.map(|p| p.trim_start_matches('=')))
        .collect();
    if expected.len() > 1 {
        problems.push(format!(
            "gpui and gpui_platform pins disagree: {expected:?}"
        ));
    }
    for (name, tree) in [("gpui", gpui), ("gpui_platform", platform)] {
        if let Tree::Versions(versions) = tree {
            if versions.len() != 1 {
                problems.push(format!(
                    "cargo tree -i {name} resolves {} versions: {versions:?}",
                    versions.len()
                ));
            }
            for pin in &expected {
                if !versions.contains(*pin) {
                    problems.push(format!(
                        "resolved {name} {versions:?} differs from the pin {pin}"
                    ));
                }
            }
        }
    }
    problems
}

/// Resolved dependency graph by package name (all targets, all kinds).
#[derive(Debug, Default)]
pub struct Graph {
    /// package -> (dependency, is_dev)
    pub edges: BTreeMap<String, Vec<(String, bool)>>,
}

impl Graph {
    /// Path from `start` to any package whose name matches `target`, if one
    /// exists. Dev-dependencies count only as `start`'s own edges, as Cargo
    /// builds them only for the package under test.
    pub fn path_to(&self, start: &str, target: &str) -> Option<Vec<String>> {
        let mut seen = BTreeSet::from([start.to_owned()]);
        let mut queue = VecDeque::from([vec![start.to_owned()]]);
        while let Some(path) = queue.pop_front() {
            let Some(last) = path.last() else { continue };
            for (dep, is_dev) in self.edges.get(last).into_iter().flatten() {
                if *is_dev && path.len() > 1 {
                    continue;
                }
                let mut next = path.clone();
                next.push(dep.clone());
                if matches(target, dep) {
                    return Some(next);
                }
                if seen.insert(dep.clone()) {
                    queue.push_back(next);
                }
            }
        }
        None
    }
}

/// No `crates/` member reaches a package matching `gpui*` (D-02).
pub fn check_no_gpui_in_crates(members: &[Member], graph: &Graph) -> Vec<String> {
    members
        .iter()
        .filter(|m| m.dir.starts_with("crates/"))
        .filter_map(|m| graph.path_to(&m.name, "gpui*"))
        .map(|path| format!("{} reaches GPUI: {}", path[0], path.join(" -> ")))
        .collect()
}

#[derive(Deserialize)]
struct FullMetadata {
    packages: Vec<FullPackage>,
    resolve: Option<Resolve>,
}

#[derive(Deserialize)]
struct FullPackage {
    id: String,
    name: String,
    dependencies: Vec<FullDep>,
}

#[derive(Deserialize)]
struct FullDep {
    name: String,
    req: String,
}

#[derive(Deserialize)]
struct Resolve {
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
    deps: Vec<NodeDep>,
}

#[derive(Deserialize)]
struct NodeDep {
    pkg: String,
    dep_kinds: Vec<DepKindInfo>,
}

#[derive(Deserialize)]
struct DepKindInfo {
    kind: Option<String>,
}

fn graph_from(meta: &FullMetadata) -> Graph {
    let names: BTreeMap<&str, &str> = meta
        .packages
        .iter()
        .map(|p| (p.id.as_str(), p.name.as_str()))
        .collect();
    let mut graph = Graph::default();
    for node in meta.resolve.iter().flat_map(|r| &r.nodes) {
        let Some(from) = names.get(node.id.as_str()) else {
            continue;
        };
        let entry = graph.edges.entry((*from).to_owned()).or_default();
        for dep in &node.deps {
            if let Some(to) = names.get(dep.pkg.as_str()) {
                let only_dev = !dep.dep_kinds.is_empty()
                    && dep
                        .dep_kinds
                        .iter()
                        .all(|k| k.kind.as_deref() == Some("dev"));
                entry.push(((*to).to_owned(), only_dev));
            }
        }
    }
    graph
}

fn kit_requirement(meta: &FullMetadata, dep: &str) -> Option<String> {
    meta.packages
        .iter()
        .filter(|p| p.name == "gpui-kit")
        .flat_map(|p| p.dependencies.iter())
        .find(|d| d.name == dep)
        .map(|d| d.req.clone())
}

fn tree(ws: &Workspace, name: &str) -> Result<Tree> {
    let out = Command::new(cargo())
        .args([
            "tree",
            "--locked",
            "--workspace",
            "--target",
            "all",
            "-e",
            "normal,build,dev",
            "-i",
            name,
            "--depth",
            "0",
            "--prefix",
            "none",
        ])
        .current_dir(&ws.root)
        .output()
        .context("running cargo tree")?;
    parse_tree(
        name,
        out.status.success(),
        &String::from_utf8_lossy(&out.stdout),
        &String::from_utf8_lossy(&out.stderr),
    )
}

fn workspace_requirement(manifest: &toml::Table, name: &str) -> Option<String> {
    manifest
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(|d| d.get(name))
        .and_then(|g| {
            g.as_str()
                .or_else(|| g.get("version").and_then(|v| v.as_str()))
        })
        .map(str::to_owned)
}

pub fn run(ws: &Workspace) -> Result<Vec<String>> {
    let text = std::fs::read_to_string(ws.path("xtask/layers.toml"))
        .context("reading xtask/layers.toml")?;
    let layers: Layers = toml::from_str(&text).context("parsing xtask/layers.toml")?;
    let mut problems = check_edges(&ws.members, &layers);

    let out = Command::new(cargo())
        .args(["metadata", "--format-version", "1", "--locked"])
        .current_dir(&ws.root)
        .output()
        .context("running cargo metadata")?;
    if !out.status.success() {
        bail!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let meta: FullMetadata =
        serde_json::from_slice(&out.stdout).context("parsing cargo metadata")?;
    problems.extend(check_no_gpui_in_crates(&ws.members, &graph_from(&meta)));

    let manifest: toml::Table = toml::from_str(&std::fs::read_to_string(ws.path("Cargo.toml"))?)?;
    let workspace_gpui = workspace_requirement(&manifest, "gpui");
    let workspace_platform = workspace_requirement(&manifest, "gpui_platform");
    let kit_gpui = kit_requirement(&meta, "gpui");
    let kit_platform = kit_requirement(&meta, "gpui_platform");
    let pins = GpuiPins {
        workspace_gpui: workspace_gpui.as_deref(),
        workspace_platform: workspace_platform.as_deref(),
        kit_gpui: kit_gpui.as_deref(),
        kit_platform: kit_platform.as_deref(),
    };
    problems.extend(check_gpui(
        &tree(ws, "gpui")?,
        &tree(ws, "gpui_platform")?,
        &pins,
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
            "owncord-platform" = []
            "owncord-client" = []
            "feat-*" = ["owncord-ui"]
            "owncord-testserver" = ["owncord-proto"]
            [dev_crates]
            names = ["owncord-testserver"]
            [third_party]
            "gpui*" = ["owncord-ui", "feat-*"]
            "gpui-kit" = ["owncord-ui"]
            "hyper*" = ["owncord-transport"]
            "*-keyring-store" = ["owncord-platform"]
            "image*" = ["owncord-client"]
            "#,
        )
        .unwrap()
    }

    fn member(name: &str, deps: &[(&str, DepKind)]) -> Member {
        Member {
            name: name.into(),
            dir: if name.starts_with("owncord-ui") || name.starts_with("feat-") {
                format!("app/{name}")
            } else {
                format!("crates/{name}")
            },
            deps: deps
                .iter()
                .map(|(n, k)| Dep {
                    name: (*n).into(),
                    kind: *k,
                    features: Vec::new(),
                    requirement: String::new(),
                })
                .collect(),
        }
    }

    fn all(extra: Member) -> Vec<Member> {
        vec![
            member("owncord-proto", &[]),
            member(
                "owncord-ui",
                &[("gpui", DepKind::Normal), ("gpui-kit", DepKind::Normal)],
            ),
            member("owncord-testserver", &[("owncord-proto", DepKind::Normal)]),
            extra,
        ]
    }

    #[test]
    fn allowed_edges_pass() {
        let ws = all(member(
            "owncord-core",
            &[
                ("owncord-proto", DepKind::Normal),
                ("owncord-testserver", DepKind::Dev),
                ("serde", DepKind::Normal),
            ],
        ));
        assert_eq!(check_edges(&ws, &layers()), Vec::<String>::new());
        let feat = all(member(
            "feat-chat",
            &[
                ("owncord-ui", DepKind::Normal),
                ("gpui_platform", DepKind::Normal),
            ],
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
            &[("owncord-testserver", DepKind::Normal)],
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
    fn glob_keys_in_third_party() {
        // Prefix glob.
        let ws = all(member(
            "owncord-core",
            &[
                ("gpui_platform", DepKind::Normal),
                ("hyper-util", DepKind::Normal),
            ],
        ));
        assert_eq!(check_edges(&ws, &layers()).len(), 2);
        // Suffix glob.
        let ws = all(member(
            "owncord-core",
            &[("windows-native-keyring-store", DepKind::Normal)],
        ));
        assert_eq!(check_edges(&ws, &layers()).len(), 1);
        let ws = all(member(
            "owncord-platform",
            &[("windows-native-keyring-store", DepKind::Normal)],
        ));
        assert!(check_edges(&ws, &layers()).is_empty());
        // An exact key beats a glob: gpui-kit is narrower than gpui*.
        let feat = all(member("feat-chat", &[("gpui-kit", DepKind::Normal)]));
        let problems = check_edges(&feat, &layers());
        assert!(
            problems.iter().any(|p| p.contains("`gpui-kit`")),
            "{problems:?}"
        );
        // Decoder crates under image*.
        let ws = all(member("owncord-core", &[("image-webp", DepKind::Normal)]));
        assert_eq!(check_edges(&ws, &layers()).len(), 1);
        let ws = all(member("owncord-client", &[("image-webp", DepKind::Normal)]));
        assert!(check_edges(&ws, &layers()).is_empty());
    }

    #[test]
    fn unlisted_member_fails() {
        let ws = all(member("owncord-mystery", &[]));
        assert!(check_edges(&ws, &layers())[0].contains("not listed"));
    }

    #[test]
    fn real_layers_file_covers_section_2_4() {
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
        let owner = |dep: &str| {
            lookup(&layers.third_party, dep)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        assert_eq!(owner("gpui-kit"), vec!["owncord-ui".to_owned()]);
        assert!(owner("gpui_platform").contains(&"owncord-app".to_owned()));
        for dep in [
            "hyper",
            "hyper-util",
            "tungstenite",
            "tokio-tungstenite",
            "tokio-rustls",
            "rustls",
            "livekit-net",
            "html5ever",
            "markup5ever",
        ] {
            assert_eq!(owner(dep), vec!["owncord-transport".to_owned()], "{dep}");
        }
        for dep in [
            "ksni",
            "keyring-core",
            "windows-native-keyring-store",
            "zbus",
        ] {
            assert_eq!(owner(dep), vec!["owncord-platform".to_owned()], "{dep}");
        }
        for dep in [
            "image",
            "png",
            "zune-jpeg",
            "gif",
            "image-webp",
            "quick_cache",
        ] {
            assert_eq!(owner(dep), vec!["owncord-client".to_owned()], "{dep}");
        }
        assert_eq!(owner("livekit"), vec!["owncord-voice".to_owned()]);
    }

    fn graph(edges: &[(&str, &str, bool)]) -> Graph {
        let mut g = Graph::default();
        for (a, b, dev) in edges {
            g.edges
                .entry((*a).to_owned())
                .or_default()
                .push(((*b).to_owned(), *dev));
        }
        g
    }

    // Edge case: GPUI arriving transitively through a third-party crate.
    #[test]
    fn transitive_gpui_in_crates_fails() {
        let g = graph(&[
            ("owncord-core", "owncord-proto", false),
            ("owncord-proto", "some-widget-lib", false),
            ("some-widget-lib", "gpui", false),
        ]);
        let ws = vec![member("owncord-core", &[]), member("owncord-ui", &[])];
        let problems = check_no_gpui_in_crates(&ws, &g);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("owncord-core -> owncord-proto -> some-widget-lib -> gpui"));
    }

    #[test]
    fn gpui_in_app_crates_and_dev_of_dependencies_is_fine() {
        let g = graph(&[
            ("owncord-ui", "gpui", false),
            ("owncord-core", "serde", false),
            // A dependency's own dev-dependency is never built for us.
            ("serde", "gpui-test-helper", true),
        ]);
        let ws = vec![member("owncord-core", &[]), member("owncord-ui", &[])];
        assert!(check_no_gpui_in_crates(&ws, &g).is_empty());
        // The member's own dev-dependency does count.
        let g = graph(&[("owncord-core", "gpui", true)]);
        assert_eq!(check_no_gpui_in_crates(&ws, &g).len(), 1);
    }

    #[test]
    fn tree_parsing() {
        assert_eq!(
            parse_tree(
                "gpui",
                false,
                "",
                "error: package ID specification `gpui` did not match any packages"
            )
            .unwrap(),
            Tree::Absent
        );
        assert_eq!(
            parse_tree("gpui_platform", true, "gpui_platform v0.3.0\n", "").unwrap(),
            Tree::Versions(BTreeSet::from(["0.3.0".to_owned()]))
        );
        let two = parse_tree(
            "gpui",
            false,
            "",
            "error: There are multiple `gpui` packages in your project, and the specification `gpui` is ambiguous.\nPlease re-run this command with one of the following specifications:\n  gpui@0.2.2\n  registry+https://github.com/rust-lang/crates.io-index#gpui@0.3.0",
        )
        .unwrap();
        assert_eq!(
            two,
            Tree::Versions(BTreeSet::from(["0.2.2".to_owned(), "0.3.0".to_owned()]))
        );
        assert!(parse_tree("gpui", false, "", "error: failed to load manifest").is_err());
    }

    fn v(s: &str) -> Tree {
        Tree::Versions(s.split(',').map(str::to_owned).collect())
    }

    #[test]
    fn gpui_version_rules() {
        let pinned = GpuiPins {
            workspace_gpui: Some("=0.3.0"),
            workspace_platform: Some("=0.3.0"),
            kit_gpui: Some("=0.3.0"),
            kit_platform: Some("=0.3.0"),
        };
        assert!(check_gpui(&v("0.3.0"), &v("0.3.0"), &pinned).is_empty());
        assert!(check_gpui(&Tree::Absent, &Tree::Absent, &GpuiPins::default()).is_empty());
        let loose = GpuiPins {
            workspace_gpui: Some("0.3"),
            ..GpuiPins::default()
        };
        assert!(
            !check_gpui(&Tree::Absent, &Tree::Absent, &loose).is_empty(),
            "loose pin"
        );
        let kit_differs = GpuiPins {
            kit_gpui: Some("=0.3.1"),
            ..pinned
        };
        assert!(
            !check_gpui(&v("0.3.0"), &v("0.3.0"), &kit_differs).is_empty(),
            "kit disagrees"
        );
        assert!(
            !check_gpui(&v("0.2.2,0.3.0"), &v("0.3.0"), &pinned).is_empty(),
            "two gpui versions"
        );
    }

    // Edge case: gpui arrives through gpui-kit while the workspace forgot to
    // pin it, or gpui_platform drifts from gpui.
    #[test]
    fn missing_workspace_pin_and_platform_drift_fail() {
        let only_kit = GpuiPins {
            kit_gpui: Some("=0.3.0"),
            kit_platform: Some("=0.3.0"),
            ..GpuiPins::default()
        };
        let problems = check_gpui(&v("0.3.0"), &v("0.3.0"), &only_kit);
        assert!(
            problems.iter().any(|p| p.contains("no exact gpui pin")),
            "{problems:?}"
        );
        let pinned = GpuiPins {
            workspace_gpui: Some("=0.3.0"),
            workspace_platform: None,
            kit_gpui: Some("=0.3.0"),
            kit_platform: Some("=0.3.0"),
        };
        let problems = check_gpui(&v("0.3.0"), &v("0.3.1"), &pinned);
        assert!(
            problems
                .iter()
                .any(|p| p.contains("resolved gpui_platform")),
            "{problems:?}"
        );
        let platform_pin = GpuiPins {
            workspace_platform: Some("=0.3.1"),
            ..pinned
        };
        assert!(
            check_gpui(&v("0.3.0"), &v("0.3.0"), &platform_pin)
                .iter()
                .any(|p| p.contains("disagree"))
        );
    }
}
