//! Owner-only file and directory permissions (section 11.1, TLS-12).
//!
//! Unix: files `0o600`, directories `0o700`. Windows: a protected DACL with a
//! single allow entry for the current user (inherited by children of a
//! directory), so no ACL from a parent folder leaks in.

use std::io;
use std::path::Path;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as os;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;

/// Restricts `path` (a file or directory) so only the current user can read
/// or write it.
///
/// # Errors
///
/// The OS error when the path is missing or its permissions cannot be set.
pub fn restrict_to_owner(path: &Path) -> io::Result<()> {
    os::restrict_to_owner(path)
}

/// [`restrict_to_owner`], unless `path` is already exactly as that leaves
/// it. For a folder that is used again: setting its permissions anew makes
/// Windows visit everything in it.
///
/// # Errors
///
/// As [`restrict_to_owner`].
pub fn keep_to_owner(path: &Path) -> io::Result<()> {
    if os::is_restricted(path).unwrap_or(false) {
        return Ok(());
    }
    os::restrict_to_owner(path)
}

/// Whether `path` is accessible to the current user only, as
/// [`restrict_to_owner`] leaves it.
///
/// # Errors
///
/// The OS error when the path is missing or its permissions cannot be read.
pub fn is_owner_only(path: &Path) -> io::Result<bool> {
    os::is_owner_only(path)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// A scratch directory removed on drop. `tempfile` belongs to
    /// owncord-persist only (xtask layers), so tests here use std.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("owncord-platform-test-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn file_and_directory_become_owner_only() {
        let dir = Scratch::new();
        let file = dir.path().join("pins.json");
        std::fs::write(&file, b"{}").unwrap();
        let sub = dir.path().join("accounts");
        std::fs::create_dir(&sub).unwrap();

        restrict_to_owner(&file).unwrap();
        restrict_to_owner(&sub).unwrap();
        assert!(is_owner_only(&file).unwrap());
        assert!(is_owner_only(&sub).unwrap());
        // What was just restricted reads as such, or a folder would be set
        // again at each start.
        assert!(os::is_restricted(&file).unwrap());
        assert!(os::is_restricted(&sub).unwrap());
        // Still usable by the owner.
        std::fs::write(&file, b"{\"v\":1}").unwrap();
        std::fs::write(sub.join("x"), b"1").unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn group_readable_file_is_not_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Scratch::new();
        let file = dir.path().join("f");
        std::fs::write(&file, b"x").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert!(!is_owner_only(&file).unwrap());
    }

    /// Edge case: a folder others may read, and one its owner cannot fully
    /// use, are both set right.
    #[cfg(unix)]
    #[test]
    fn a_folder_with_other_permissions_is_restricted_again() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Scratch::new();
        for other in [0o755, 0o500] {
            let mode = std::fs::Permissions::from_mode(other);
            std::fs::set_permissions(dir.path(), mode).unwrap();
            keep_to_owner(dir.path()).unwrap();
            let now = std::fs::metadata(dir.path()).unwrap().permissions();
            assert_eq!(now.mode() & 0o7777, 0o700, "{other:o}");
        }
    }

    /// Setting the permissions moves a folder's change time, so a second
    /// call that leaves it alone does not.
    #[cfg(unix)]
    #[test]
    fn a_folder_already_restricted_is_left_alone() {
        use std::os::unix::fs::MetadataExt;
        let (dir, clock) = (Scratch::new(), Scratch::new());
        let changed = |path: &Path| {
            let meta = std::fs::metadata(path).unwrap();
            (meta.ctime(), meta.ctime_nsec())
        };
        keep_to_owner(dir.path()).unwrap();
        let before = changed(dir.path());
        // The file system's clock moves in steps.
        let file = clock.path().join("now");
        while std::fs::write(&file, b"x").is_err() || changed(&file) <= before {
            std::thread::yield_now();
        }
        keep_to_owner(dir.path()).unwrap();
        assert_eq!(changed(dir.path()), before);
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_are_refused_and_the_target_is_untouched() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Scratch::new();
        let target = dir.path().join("target");
        std::fs::write(&target, b"x").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(restrict_to_owner(&link).is_err());
        assert!(keep_to_owner(&link).is_err());
        assert!(is_owner_only(&link).is_err());
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644);
    }

    #[test]
    fn missing_path_is_an_error() {
        let dir = Scratch::new();
        assert!(restrict_to_owner(&dir.path().join("absent")).is_err());
        assert!(keep_to_owner(&dir.path().join("absent")).is_err());
        assert!(is_owner_only(&dir.path().join("absent")).is_err());
    }
}
