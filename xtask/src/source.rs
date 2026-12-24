//! Walking and parsing Rust sources of workspace members.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::workspace::{Workspace, rel_string};

/// Folders without our code: build output, test data, patched upstream crates
/// and throwaway probes.
const SKIPPED: &[&str] = &["target", "fixtures", "patches", "probes"];

/// A parsed source file.
pub struct SourceFile {
    /// Path relative to the workspace root, `/`-separated.
    pub rel: String,
    pub text: String,
    pub ast: syn::File,
}

/// Every `.rs` file of one member, without nested packages (each package is
/// visited as its own member).
pub fn member_sources(ws: &Workspace, member_dir: &str) -> Result<Vec<SourceFile>> {
    let mut files = Vec::new();
    collect(&ws.path(member_dir), false, &mut files)?;
    read(ws, files)
}

/// Every `.rs` file we write: all packages, the ones with their own lockfile
/// too, without the patched upstream crates and the throwaway probes.
pub fn all_sources(ws: &Workspace) -> Result<Vec<SourceFile>> {
    let mut files = Vec::new();
    collect(&ws.root, true, &mut files)?;
    read(ws, files)
}

/// A file of the repository as it was at `revision`, or `None` where it did
/// not exist yet.
pub fn at_revision(ws: &Workspace, revision: &str, rel: &str) -> Result<Option<String>> {
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(&ws.root)
            .args(args)
            .output()
            .context("running git")
    };
    let known = git(&["cat-file", "-e", &format!("{revision}^{{commit}}")])?;
    if !known.status.success() {
        bail!("git does not know the revision `{revision}`");
    }
    let file = git(&["show", &format!("{revision}:{rel}")])?;
    Ok(file
        .status
        .success()
        .then(|| String::from_utf8_lossy(&file.stdout).into_owned()))
}

fn read(ws: &Workspace, mut files: Vec<PathBuf>) -> Result<Vec<SourceFile>> {
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?;
            let ast =
                syn::parse_file(&text).with_context(|| format!("parsing {}", path.display()))?;
            let rel = path
                .strip_prefix(&ws.root)
                .map(rel_string)
                .unwrap_or_else(|_| path.display().to_string());
            Ok(SourceFile { rel, text, ast })
        })
        .collect()
}

fn collect(dir: &Path, nested: bool, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("listing {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        if entry.file_type()?.is_dir() {
            let name = name.to_string_lossy();
            if SKIPPED.contains(&&*name) || name.starts_with('.') {
                continue;
            }
            if nested || !path.join("Cargo.toml").is_file() {
                collect(&path, nested, out)?;
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// 1-based line of a span.
pub fn line(span: proc_macro2::Span) -> usize {
    span.start().line
}
