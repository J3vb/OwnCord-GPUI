//! Owner-only file and directory permissions (section 11.1, TLS-12).
//!
//! Unix: files `0o600`, directories `0o700`. Windows: a protected DACL with a
//! single allow entry for the current user (inherited by children of a
//! directory), so no ACL from a parent folder leaks in.

use std::io;
use std::path::Path;

/// Restricts `path` (a file or directory) so only the current user can read
/// or write it.
///
/// # Errors
///
/// The OS error when the path is missing or its permissions cannot be set.
pub fn restrict_to_owner(path: &Path) -> io::Result<()> {
    imp::restrict_to_owner(path)
}

/// Whether `path` is accessible to the current user only, as
/// [`restrict_to_owner`] leaves it.
///
/// # Errors
///
/// The OS error when the path is missing or its permissions cannot be read.
pub fn is_owner_only(path: &Path) -> io::Result<bool> {
    imp::is_owner_only(path)
}

#[cfg(unix)]
mod imp {
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use std::path::Path;

    const FILE_MODE: u32 = 0o600;
    const DIR_MODE: u32 = 0o700;

    /// Opens `path` itself, never a symbolic link's target (`O_NOFOLLOW`
    /// fails with `ELOOP`), without blocking on a FIFO. Mode checks and
    /// changes then go through this handle (`fstat`, `fchmod`), so the
    /// object checked is the object changed.
    fn open_no_follow(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
    }

    pub(super) fn restrict_to_owner(path: &Path) -> io::Result<()> {
        let file = open_no_follow(path)?;
        let meta = file.metadata()?;
        let mode = if meta.is_dir() { DIR_MODE } else { FILE_MODE };
        // `File::set_permissions` is `fchmod` on the open handle.
        file.set_permissions(std::fs::Permissions::from_mode(mode))
    }

    pub(super) fn is_owner_only(path: &Path) -> io::Result<bool> {
        let file = open_no_follow(path)?;
        Ok(file.metadata()?.permissions().mode() & 0o077 == 0)
    }
}

#[cfg(windows)]
#[path = "perms_windows.rs"]
mod imp;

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
        assert!(is_owner_only(&link).is_err());
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644);
    }

    #[test]
    fn missing_path_is_an_error() {
        let dir = Scratch::new();
        assert!(restrict_to_owner(&dir.path().join("absent")).is_err());
        assert!(is_owner_only(&dir.path().join("absent")).is_err());
    }
}
