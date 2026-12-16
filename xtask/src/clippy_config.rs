//! `check-clippy-config`: `app/clippy.toml` replaces the root `clippy.toml`
//! for app crates (clippy reads the nearest file only), so it must contain
//! every root setting and every root disallowed path, plus its own extras.

use anyhow::{Context, Result};

use crate::workspace::Workspace;

const LIST_KEYS: &[&str] = &[
    "disallowed-methods",
    "disallowed-types",
    "disallowed-macros",
];

fn entry_path(v: &toml::Value) -> Option<&str> {
    v.as_str()
        .or_else(|| v.get("path").and_then(|p| p.as_str()))
}

/// Problems with `nested` as a superset of `root`.
pub fn check_superset(root: &toml::Table, nested: &toml::Table, nested_name: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for (key, value) in root {
        let Some(other) = nested.get(key) else {
            problems.push(format!("{nested_name} lacks `{key}` from clippy.toml"));
            continue;
        };
        if LIST_KEYS.contains(&key.as_str()) {
            let theirs: Vec<&str> = other
                .as_array()
                .map(|a| a.iter().filter_map(entry_path).collect())
                .unwrap_or_default();
            for path in value
                .as_array()
                .map(|a| a.iter().filter_map(entry_path).collect::<Vec<_>>())
                .unwrap_or_default()
            {
                if !theirs.contains(&path) {
                    problems.push(format!(
                        "{nested_name} `{key}` lacks `{path}` from clippy.toml"
                    ));
                }
            }
        } else if other != value {
            problems.push(format!("{nested_name} `{key}` differs from clippy.toml"));
        }
    }
    problems
}

pub fn run(ws: &Workspace) -> Result<Vec<String>> {
    let read = |rel: &str| -> Result<toml::Table> {
        toml::from_str(
            &std::fs::read_to_string(ws.path(rel)).with_context(|| format!("reading {rel}"))?,
        )
        .with_context(|| format!("parsing {rel}"))
    };
    let root = read("clippy.toml")?;
    let app = read("app/clippy.toml")?;
    Ok(check_superset(&root, &app, "app/clippy.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> toml::Table {
        toml::from_str(s).unwrap()
    }

    #[test]
    fn superset_passes() {
        let root = t(r#"allow-unwrap-in-tests = true
            disallowed-methods = [{ path = "a::b", reason = "r" }]"#);
        let app = t(r#"allow-unwrap-in-tests = true
            disallowed-methods = [{ path = "a::b", reason = "r" }, { path = "std::fs::write", reason = "app" }]"#);
        assert!(check_superset(&root, &app, "app").is_empty());
    }

    // Edge case: a ban added to the root file but forgotten in app/clippy.toml.
    #[test]
    fn missing_entry_or_setting_fails() {
        let root = t(r#"allow-unwrap-in-tests = true
            disallowed-methods = [{ path = "a::b" }, "c::d"]"#);
        let app = t(r#"allow-unwrap-in-tests = false
            disallowed-methods = [{ path = "a::b" }]"#);
        let problems = check_superset(&root, &app, "app");
        assert_eq!(problems.len(), 2, "{problems:?}");
    }

    #[test]
    fn real_files_are_consistent() {
        let dir = env!("CARGO_MANIFEST_DIR");
        let root = t(&std::fs::read_to_string(format!("{dir}/../clippy.toml")).unwrap());
        let app = t(&std::fs::read_to_string(format!("{dir}/../app/clippy.toml")).unwrap());
        assert_eq!(
            check_superset(&root, &app, "app/clippy.toml"),
            Vec::<String>::new()
        );
    }
}
