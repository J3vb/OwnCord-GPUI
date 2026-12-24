//! Walking and parsing Rust sources of workspace members.

use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::workspace::Workspace;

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
    let mut files = tracked(ws)?;
    let folder = format!("{member_dir}/");
    files.retain(|rel| rel.starts_with(&folder) && is_ours(rel));
    let nested: Vec<String> = files
        .iter()
        .filter_map(|rel| rel.strip_suffix("Cargo.toml"))
        .filter(|package| *package != folder)
        .map(str::to_owned)
        .collect();
    files.retain(|rel| !nested.iter().any(|package| rel.starts_with(package)));
    read(ws, files)
}

/// Every `.rs` file we write: all packages, the ones with their own lockfile
/// too, without the patched upstream crates and the throwaway probes.
pub fn all_sources(ws: &Workspace) -> Result<Vec<SourceFile>> {
    let mut files = tracked(ws)?;
    files.retain(|rel| is_ours(rel));
    read(ws, files)
}

/// Every file of the repository, also one git does not know yet, without what
/// it ignores.
pub fn tracked(ws: &Workspace) -> Result<Vec<String>> {
    let known = [
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ];
    let files = git(ws, &known)?.context("git ls-files failed")?;
    let there = |rel: &&str| !rel.is_empty() && ws.path(rel).exists();
    Ok(files.split('\0').filter(there).map(str::to_owned).collect())
}

/// Whether a file is our own text: no test data, and not in a patched upstream
/// crate or a throwaway probe.
pub fn is_ours(rel: &str) -> bool {
    let copied = |top: &str| {
        let below = rel.strip_prefix(top);
        below.is_some_and(|below| below.contains('/'))
    };
    !copied("patches/") && !copied("probes/") && !rel.contains("/fixtures/")
}

/// What git answers, or `None` where it ends with an error.
fn git(ws: &Workspace, args: &[&str]) -> Result<Option<String>> {
    let mut git = Command::new("git");
    let out = git.arg("-C").arg(&ws.root).args(args).output();
    let out = out.context("running git")?;
    let text = || String::from_utf8_lossy(&out.stdout).into_owned();
    Ok(out.status.success().then(text))
}

/// A file of the repository as it was at `revision`, or `None` where it did
/// not exist yet.
pub fn at_revision(ws: &Workspace, revision: &str, rel: &str) -> Result<Option<String>> {
    if git(ws, &["cat-file", "-e", &format!("{revision}^{{commit}}")])?.is_none() {
        bail!("git does not know the revision `{revision}`");
    }
    git(ws, &["show", &format!("{revision}:{rel}")])
}

/// The files of a folder as they were at `revision`: path and text.
pub fn folder_at_revision(
    ws: &Workspace,
    revision: &str,
    folder: &str,
) -> Result<Vec<(String, String)>> {
    let names = git(
        ws,
        &["ls-tree", "-r", "--name-only", revision, "--", folder],
    )?;
    let names = names.with_context(|| format!("listing {folder} at `{revision}`"))?;
    let mut files = Vec::new();
    for rel in names.lines() {
        let text = at_revision(ws, revision, rel)?.unwrap_or_default();
        files.push((rel.to_owned(), text));
    }
    Ok(files)
}

/// The files that differ from `revision`, also new and deleted ones.
pub fn changed(ws: &Workspace, revision: &str) -> Result<Vec<String>> {
    let differ = ["diff", "-z", "--name-only", "--no-renames", revision];
    let new = ["ls-files", "-z", "--others", "--exclude-standard"];
    let mut files = Vec::new();
    for args in [&differ[..], &new] {
        let names = git(ws, args)?.with_context(|| format!("git {}", args.join(" ")))?;
        let names = names.split('\0').filter(|name| !name.is_empty());
        files.extend(names.map(str::to_owned));
    }
    Ok(files)
}

/// Reads and parses the Rust files among `files`.
fn read(ws: &Workspace, mut files: Vec<String>) -> Result<Vec<SourceFile>> {
    files.retain(|rel| rel.ends_with(".rs"));
    files.sort();
    files
        .into_iter()
        .map(|rel| {
            let text =
                std::fs::read_to_string(ws.path(&rel)).with_context(|| format!("reading {rel}"))?;
            let ast = syn::parse_file(&text).with_context(|| format!("parsing {rel}"))?;
            Ok(SourceFile { rel, text, ast })
        })
        .collect()
}

/// 1-based line of a span.
pub fn line(span: proc_macro2::Span) -> usize {
    span.start().line
}
