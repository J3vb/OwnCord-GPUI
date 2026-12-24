//! `check-unsafe`: `unsafe` only in owncord-platform (section 2.4 item 3).
//!
//! Two parts: every other member inherits the workspace lints (which forbid
//! `unsafe_code`), and no source file outside the platform crate contains an
//! `unsafe` block, fn, impl, trait, extern block or attribute. The platform
//! crate's own lint table must equal the workspace table except for the
//! unsafe-related keys.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use syn::visit::Visit;

use crate::source::{SourceFile, line, member_sources};
use crate::workspace::Workspace;

pub const UNSAFE_CRATE: &str = "owncord-platform";

/// Lints the platform crate sets beyond the workspace table.
const PLATFORM_EXTRA: &[(&str, &str, &str)] = &[
    ("rust", "unsafe_code", "allow"),
    ("rust", "unsafe_op_in_unsafe_fn", "deny"),
    ("clippy", "undocumented_unsafe_blocks", "deny"),
    ("clippy", "multiple_unsafe_ops_per_block", "deny"),
];

#[derive(Default)]
struct UnsafeFinder {
    lines: Vec<(usize, &'static str)>,
}

impl<'ast> Visit<'ast> for UnsafeFinder {
    fn visit_expr_unsafe(&mut self, node: &'ast syn::ExprUnsafe) {
        self.lines
            .push((line(node.unsafe_token.span), "unsafe block"));
        syn::visit::visit_expr_unsafe(self, node);
    }
    fn visit_signature(&mut self, node: &'ast syn::Signature) {
        if let syn::Safety::Unsafe(t) = &node.safety {
            self.lines.push((line(t.span), "unsafe fn"));
        }
        syn::visit::visit_signature(self, node);
    }
    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        if let Some(t) = &node.unsafety {
            self.lines.push((line(t.span), "unsafe impl"));
        }
        syn::visit::visit_item_impl(self, node);
    }
    fn visit_item_trait(&mut self, node: &'ast syn::ItemTrait) {
        if let Some(t) = &node.unsafety {
            self.lines.push((line(t.span), "unsafe trait"));
        }
        syn::visit::visit_item_trait(self, node);
    }
    fn visit_item_foreign_mod(&mut self, node: &'ast syn::ItemForeignMod) {
        self.lines
            .push((line(node.abi.extern_token.span), "extern block"));
        syn::visit::visit_item_foreign_mod(self, node);
    }
    fn visit_attribute(&mut self, node: &'ast syn::Attribute) {
        if node.path().is_ident("unsafe") {
            self.lines
                .push((line(node.pound_token.span), "unsafe attribute"));
        }
        syn::visit::visit_attribute(self, node);
    }
}

/// `unsafe` occurrences in one file as `path:line: what`.
pub fn find_unsafe(file: &SourceFile) -> Vec<String> {
    let mut finder = UnsafeFinder::default();
    finder.visit_file(&file.ast);
    finder
        .lines
        .into_iter()
        .map(|(l, what)| format!("{}:{l}: {what} outside {UNSAFE_CRATE}", file.rel))
        .collect()
}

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
        if member.name != UNSAFE_CRATE {
            for file in member_sources(ws, &member.dir)? {
                problems.extend(find_unsafe(&file));
            }
        }
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(code: &str) -> SourceFile {
        SourceFile {
            rel: "crates/x/src/lib.rs".into(),
            text: code.to_owned(),
            ast: syn::parse_file(code).unwrap(),
        }
    }

    #[test]
    fn finds_every_unsafe_form() {
        let found = find_unsafe(&file(
            r#"
            fn a() { let _ = unsafe { 1 }; }
            unsafe fn b() {}
            unsafe impl Send for X {}
            unsafe trait T {}
            unsafe extern "C" { fn c(); }
            #[unsafe(no_mangle)] fn d() {}
            impl X { unsafe fn e(&self) {} }
            "#,
        ));
        let kinds: Vec<_> = found
            .iter()
            .map(|f| f.split(": ").nth(1).unwrap_or_default().to_owned())
            .collect();
        for k in [
            "unsafe block",
            "unsafe fn",
            "unsafe impl",
            "unsafe trait",
            "extern block",
            "unsafe attribute",
        ] {
            assert!(
                kinds.iter().any(|x| x.starts_with(k)),
                "{k} missing from {found:?}"
            );
        }
        assert!(found[0].starts_with("crates/x/src/lib.rs:2:"), "{found:?}");
    }

    // Edge case: the word appearing in strings, comments and identifiers is
    // not code.
    #[test]
    fn ignores_text_mentions() {
        let found = find_unsafe(&file(
            r#"
            // unsafe { }
            /// unsafe fn in docs
            fn not_unsafe() { let _s = "unsafe { x }"; let unsafe_count = 1; let _ = unsafe_count; }
            "#,
        ));
        assert!(found.is_empty(), "{found:?}");
    }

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
