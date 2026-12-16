//! `owncord-testutil` (dev).
//!
//! Owns: test helpers shared by the workspace. Phase 0 ships the fixture
//! locator; temp dirs, paused time and assertion helpers arrive with the
//! first crates that need them (step 1).
//!
//! Never: a normal dependency of a production crate. It is used through
//! `[dev-dependencies]` only (`cargo xtask check-deps` enforces this).
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

use std::path::{Component, Path, PathBuf};

/// Why a fixture path was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum FixtureError {
    /// The relative path was absolute or climbed out with `..`.
    OutsideFixtures(PathBuf),
    /// No file exists at the resolved path.
    Missing(PathBuf),
    /// The file exists but could not be read as UTF-8 text.
    Unreadable(PathBuf, std::io::ErrorKind),
}

/// Resolves `relative` under `<crate_dir>/fixtures/` and checks that the file
/// exists. Pass `env!("CARGO_MANIFEST_DIR")` as `crate_dir`.
pub fn fixture_path(crate_dir: &str, relative: &str) -> Result<PathBuf, FixtureError> {
    let rel = Path::new(relative);
    let escapes = rel
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir));
    if escapes || relative.is_empty() {
        return Err(FixtureError::OutsideFixtures(rel.to_path_buf()));
    }
    let path = Path::new(crate_dir).join("fixtures").join(rel);
    if path.is_file() {
        Ok(path)
    } else {
        Err(FixtureError::Missing(path))
    }
}

/// Reads a fixture as UTF-8 text.
pub fn read_fixture(crate_dir: &str, relative: &str) -> Result<String, FixtureError> {
    let path = fixture_path(crate_dir, relative)?;
    std::fs::read_to_string(&path).map_err(|err| FixtureError::Unreadable(path, err.kind()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = env!("CARGO_MANIFEST_DIR");

    #[test]
    fn finds_existing_fixture() {
        let path = fixture_path(DIR, "sample.txt").unwrap();
        assert!(path.ends_with("fixtures/sample.txt"));
        assert_eq!(read_fixture(DIR, "sample.txt").unwrap().trim(), "fixture");
    }

    #[test]
    fn refuses_paths_outside_fixtures() {
        for bad in ["../Cargo.toml", "/etc/passwd", "a/../../b", ""] {
            assert!(
                matches!(
                    fixture_path(DIR, bad),
                    Err(FixtureError::OutsideFixtures(_))
                ),
                "{bad}"
            );
        }
        assert!(matches!(
            fixture_path(DIR, "nope.txt"),
            Err(FixtureError::Missing(_))
        ));
    }
}
