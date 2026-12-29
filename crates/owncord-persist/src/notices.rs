//! The licences of the libraries in the app, a file in its packages.

use std::path::{Path, PathBuf};

const FILE: &str = "third-party-notices.html";

/// The file of this app; `None` in a build that did not come from a package.
#[must_use]
pub fn third_party_notices() -> Option<PathBuf> {
    beside(&owncord_platform::install::program().ok()?)
}

/// Beside the app on Windows, in the share folder of the same tree in a .deb
/// and an AppImage.
fn beside(exe: &Path) -> Option<PathBuf> {
    let folder = exe.parent()?;
    [
        folder.join(FILE),
        folder.join("../share/doc/owncord-native").join(FILE),
    ]
    .into_iter()
    .find(|file| file.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_are_found_where_each_package_has_them() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let doc = dir.path().join("share/doc/owncord-native");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&doc).unwrap();
        let exe = bin.join("owncord-native");
        assert_eq!(beside(&exe), None);
        std::fs::write(doc.join(FILE), "linux").unwrap();
        let read = || std::fs::read_to_string(beside(&exe).unwrap()).unwrap();
        assert_eq!(read(), "linux");
        std::fs::write(bin.join(FILE), "windows").unwrap();
        assert_eq!(read(), "windows");
    }
}
