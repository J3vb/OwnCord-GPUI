//! Loading the workspace through `cargo metadata`.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// Kind of a declared dependency.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepKind {
    Normal,
    Dev,
    Build,
}

/// One declared dependency of a workspace member.
#[derive(Clone, Debug)]
pub struct Dep {
    pub name: String,
    pub kind: DepKind,
    pub features: Vec<String>,
    /// The version it asks for, as cargo writes it (`^1.2`, `=0.3.0`).
    pub requirement: String,
}

/// A workspace member.
#[derive(Clone, Debug)]
pub struct Member {
    pub name: String,
    /// Package directory relative to the workspace root, `/`-separated.
    pub dir: String,
    pub deps: Vec<Dep>,
}

#[derive(Debug)]
pub struct Workspace {
    pub root: PathBuf,
    pub members: Vec<Member>,
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_members: Vec<String>,
    workspace_root: PathBuf,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    id: String,
    manifest_path: PathBuf,
    dependencies: Vec<MetaDep>,
}

#[derive(Deserialize)]
struct MetaDep {
    name: String,
    kind: Option<String>,
    features: Vec<String>,
    req: String,
}

impl Workspace {
    pub fn load() -> Result<Self> {
        let out = Command::new(cargo())
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ])
            .output()
            .context("running cargo metadata")?;
        if !out.status.success() {
            bail!(
                "cargo metadata failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        let meta: Metadata =
            serde_json::from_slice(&out.stdout).context("parsing cargo metadata")?;
        let mut members = Vec::new();
        for pkg in meta.packages {
            if !meta.workspace_members.contains(&pkg.id) {
                continue;
            }
            let dir = pkg
                .manifest_path
                .parent()
                .and_then(|d| d.strip_prefix(&meta.workspace_root).ok())
                .map(rel_string)
                .unwrap_or_default();
            let deps = pkg
                .dependencies
                .into_iter()
                .map(|d| Dep {
                    name: d.name,
                    kind: match d.kind.as_deref() {
                        Some("dev") => DepKind::Dev,
                        Some("build") => DepKind::Build,
                        _ => DepKind::Normal,
                    },
                    features: d.features,
                    requirement: d.req,
                })
                .collect();
            members.push(Member {
                name: pkg.name,
                dir,
                deps,
            });
        }
        members.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Self {
            root: meta.workspace_root,
            members,
        })
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

/// `/`-separated relative path, the same on every OS.
pub fn rel_string(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// The cargo binary that invoked us, so the pinned toolchain is used.
pub fn cargo() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned())
}
