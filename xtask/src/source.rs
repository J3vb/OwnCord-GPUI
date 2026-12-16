//! Walking and parsing Rust sources of workspace members.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::workspace::{Workspace, rel_string};

/// A parsed source file.
pub struct SourceFile {
    /// Path relative to the workspace root, `/`-separated.
    pub rel: String,
    pub ast: syn::File,
}

/// Every `.rs` file of one member, skipping `target/`, `fixtures/` and
/// nested packages (each package is visited as its own member).
pub fn member_sources(ws: &Workspace, member_dir: &str) -> Result<Vec<SourceFile>> {
    let mut files = Vec::new();
    collect(&ws.path(member_dir), &mut files)?;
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
            Ok(SourceFile { rel, ast })
        })
        .collect()
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("listing {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        if entry.file_type()?.is_dir() {
            // Skip build output, fixtures (data) and nested packages.
            if name == "target" || name == "fixtures" || path.join("Cargo.toml").is_file() {
                continue;
            }
            collect(&path, out)?;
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
