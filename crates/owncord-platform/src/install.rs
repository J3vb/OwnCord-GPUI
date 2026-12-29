//! How this copy of the app was installed, and putting a new version in its
//! place (section 13).
//!
//! The new version is a [`HeldFile`] while it is checked and used: on
//! Windows nobody can write, move or delete it meanwhile, so what was
//! checked is what runs.

pub mod autostart;
pub mod instance;
pub mod scheme;

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// How this copy of the app was installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallKind {
    /// By our Windows installer.
    WindowsInstaller,
    /// Not at all: it runs from this AppImage file.
    AppImage(PathBuf),
    /// By the system's package manager, which also updates it.
    SystemPackage,
    /// A copy put somewhere by hand, or a build of a developer.
    Other,
}

/// What our installer leaves beside the program.
#[cfg(any(windows, test))]
const UNINSTALLER: &str = "uninstall.exe";

/// The arguments that make our installer replace a running copy: as an
/// update, with only a progress window, and starting the app at the end.
#[cfg(windows)]
const UPDATE_ARGS: &[&str] = &["/UPDATE", "/P", "/R"];

/// Where this program is, to start it again or to name it to the system: a
/// package that was updated while the app ran put its new file there.
///
/// # Errors
///
/// When the system does not say.
pub fn program() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    #[cfg(target_os = "linux")]
    let exe = replaced(&exe).unwrap_or(exe);
    Ok(exe)
}

/// The new file of a program whose own was replaced: Linux then says
/// `<path> (deleted)`.
#[cfg(target_os = "linux")]
fn replaced(exe: &Path) -> Option<PathBuf> {
    let path = PathBuf::from(exe.to_str()?.strip_suffix(" (deleted)")?);
    (!exe.exists() && path.is_file()).then_some(path)
}

/// How this copy was installed.
#[must_use]
pub fn kind() -> InstallKind {
    let Ok(exe) = program() else {
        return InstallKind::Other;
    };
    #[cfg(windows)]
    return windows_kind(&exe);
    #[cfg(not(windows))]
    return linux_kind(&exe, own_appimage(&exe));
}

#[cfg(any(windows, test))]
fn windows_kind(exe: &Path) -> InstallKind {
    if exe.with_file_name(UNINSTALLER).is_file() {
        InstallKind::WindowsInstaller
    } else {
        InstallKind::Other
    }
}

/// The AppImage file that the program `exe` runs from, if it does.
#[cfg(not(windows))]
pub(crate) fn own_appimage(exe: &Path) -> Option<PathBuf> {
    let path = |name| std::env::var_os(name).map(PathBuf::from);
    appimage_of(exe, path("APPIMAGE")?, &path("APPDIR")?)
}

/// `image` and `mount` are what the AppImage runtime sets. Programs started
/// from another AppImage inherit them, so the program must be in that mount.
#[cfg(not(windows))]
fn appimage_of(exe: &Path, image: PathBuf, mount: &Path) -> Option<PathBuf> {
    // The system gives the program's path without links.
    let ours = mount.is_absolute()
        && (exe.starts_with(mount) || mount.canonicalize().is_ok_and(|m| exe.starts_with(m)));
    (ours && image.is_absolute() && image.is_file()).then_some(image)
}

#[cfg(not(windows))]
fn linux_kind(exe: &Path, appimage: Option<PathBuf>) -> InstallKind {
    match appimage {
        Some(image) => InstallKind::AppImage(image),
        None if exe.starts_with("/usr") && !exe.starts_with("/usr/local") => {
            InstallKind::SystemPackage
        }
        None => InstallKind::Other,
    }
}

/// A file that stays as it is while this value lives (Windows; on Linux the
/// open file is the one that is read, whatever its name points at later).
#[derive(Debug)]
pub struct HeldFile {
    file: File,
    path: PathBuf,
}

impl HeldFile {
    /// Holds the file at `path`. Blocking, as is all of this module.
    ///
    /// # Errors
    ///
    /// When it cannot be opened, for example because it is still written.
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

            options.share_mode(FILE_SHARE_READ);
        }
        Ok(Self {
            file: options.open(path)?,
            path: path.to_path_buf(),
        })
    }

    /// Reads the file from its start.
    ///
    /// # Errors
    ///
    /// As [`Seek::seek`].
    pub fn reader(&mut self) -> io::Result<impl Read + '_> {
        self.file.seek(SeekFrom::Start(0))?;
        Ok(&mut self.file)
    }

    /// Starts the file as our installer. It waits for this app to end,
    /// replaces it and starts the new version: quit right after.
    ///
    /// # Errors
    ///
    /// When it did not start; nothing changed.
    #[cfg(windows)]
    pub fn run_installer(self) -> io::Result<()> {
        use std::os::windows::process::CommandExt as _;

        let mut installer = std::process::Command::new(&self.path);
        installer.args(UPDATE_ARGS);
        // The copy that runs is replaced, also when another one was installed
        // later. The installer reads this one last and without quotes.
        let exe = std::env::current_exe()?;
        if windows_kind(&exe) == InstallKind::WindowsInstaller
            && let Some(folder) = exe.parent()
        {
            let mut into = std::ffi::OsString::from("/D=");
            into.push(folder);
            installer.raw_arg(into);
        }
        installer.spawn().map(drop)
    }

    /// Puts the file, which is in the same folder, in the place of the
    /// AppImage `current` in one step. The one replaced stays beside it as
    /// `<name>.old`. The app that runs is not touched until it is started
    /// again.
    ///
    /// # Errors
    ///
    /// When the folder or the files do not allow it, or another file took the
    /// name of this one meanwhile; `current` is then as it was.
    #[cfg(unix)]
    pub fn replace_appimage(self, current: &Path) -> io::Result<()> {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

        let mode = std::fs::metadata(current)?.permissions().mode();
        // Who may read and start it stays as it was; the owner always may.
        self.file
            .set_permissions(std::fs::Permissions::from_mode(mode & 0o777 | 0o700))?;
        self.file.sync_all()?;
        let old = beside(current, ".old");
        match std::fs::remove_file(&old) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        // A second name where the disk has those, else a copy: `current`
        // itself is never away.
        if std::fs::hard_link(current, &old).is_err() {
            std::fs::copy(current, &old)?;
        }
        // The rename goes by name: it must still be the file held here.
        let (held, named) = (
            self.file.metadata()?,
            std::fs::symlink_metadata(&self.path)?,
        );
        if (held.dev(), held.ino()) != (named.dev(), named.ino()) {
            return Err(io::Error::other("the new version was replaced"));
        }
        std::fs::rename(&self.path, current)
    }
}

/// `path` with `end` after its name.
#[must_use]
pub fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(end);
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("oc-install-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    // Its paths are absolute on Linux only, and so is the code.
    #[cfg(unix)]
    #[test]
    fn an_appimage_counts_only_from_its_own_mount() {
        let dir = folder("kind");
        let image = dir.join("OwnCord.AppImage");
        std::fs::write(&image, "x").unwrap();
        let mount = Path::new("/tmp/.mount_OwnCab12");
        let exe = Path::new("/tmp/.mount_OwnCab12/usr/bin/owncord-native");
        let of = |exe: &Path, image: &Path| appimage_of(exe, image.to_path_buf(), mount);
        assert_eq!(of(exe, &image), Some(image.clone()));
        assert_eq!(of(exe, &dir.join("gone")), None);
        assert_eq!(appimage_of(exe, image.clone(), Path::new("")), None);
        // Started from another AppImage: its variables, our own program.
        for (own, kind) in [
            ("/usr/bin/owncord-native", InstallKind::SystemPackage),
            ("/usr/local/bin/owncord-native", InstallKind::Other),
            ("/home/me/owncord-native", InstallKind::Other),
        ] {
            let own = Path::new(own);
            assert_eq!(of(own, &image), None, "{own:?}");
            assert_eq!(linux_kind(own, None), kind, "{own:?}");
        }
        // The runtime names its mount through a link in the temp folder.
        let real = dir.join("mount");
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, dir.join("link")).unwrap();
        let exe = real.canonicalize().unwrap().join("usr/bin/owncord-native");
        assert_eq!(
            appimage_of(&exe, image.clone(), &dir.join("link")),
            Some(image)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Edge case: the package was updated while the app ran. What it writes
    /// down and starts is the new program, not a name no file has.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_that_was_replaced_is_found_under_its_own_name() {
        let dir = folder("replaced");
        let exe = dir.join("owncord-native");
        let said = dir.join("owncord-native (deleted)");
        assert_eq!(replaced(&said), None, "no new one there");
        std::fs::write(&exe, "new").unwrap();
        assert_eq!(replaced(&said), Some(exe.clone()));
        assert_eq!(replaced(&exe), None);
        std::fs::write(&said, "its real name").unwrap();
        assert_eq!(replaced(&said), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_program_beside_our_uninstaller_was_installed() {
        let dir = folder("nsis");
        let exe = dir.join("owncord-native.exe");
        assert_eq!(windows_kind(&exe), InstallKind::Other);
        std::fs::write(dir.join(UNINSTALLER), "x").unwrap();
        assert_eq!(windows_kind(&exe), InstallKind::WindowsInstaller);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_appimage_is_replaced_in_one_step_and_the_old_one_kept() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = folder("replace");
        let image = dir.join("OwnCord.AppImage");
        let new = beside(&image, ".new");
        for round in ["two", "three"] {
            if round == "two" {
                std::fs::write(&image, "one").unwrap();
                std::fs::set_permissions(&image, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let before = std::fs::read(&image).unwrap();
            std::fs::write(&new, round).unwrap();
            HeldFile::open(&new)
                .unwrap()
                .replace_appimage(&image)
                .unwrap();
            assert_eq!(std::fs::read(&image).unwrap(), round.as_bytes());
            assert_eq!(std::fs::read(beside(&image, ".old")).unwrap(), before);
            let mode = std::fs::metadata(&image).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755);
            assert!(!new.exists());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn another_file_under_the_same_name_is_not_put_in_place() {
        let dir = folder("swapped");
        let image = dir.join("OwnCord.AppImage");
        let new = beside(&image, ".new");
        std::fs::write(&image, "one").unwrap();
        std::fs::write(&new, "checked").unwrap();
        let held = HeldFile::open(&new).unwrap();
        // Another file, not other text in the same one.
        std::fs::write(dir.join("other"), "not checked").unwrap();
        std::fs::rename(dir.join("other"), &new).unwrap();
        assert!(held.replace_appimage(&image).is_err());
        assert_eq!(std::fs::read(&image).unwrap(), b"one");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_held_file_cannot_be_changed_or_replaced() {
        let dir = folder("held");
        let file = dir.join("setup.exe");
        std::fs::write(&file, "good").unwrap();
        let mut held = HeldFile::open(&file).unwrap();
        assert!(std::fs::write(&file, "evil").is_err());
        assert!(std::fs::rename(&file, dir.join("away.exe")).is_err());
        assert!(std::fs::remove_file(&file).is_err());
        let mut text = String::new();
        held.reader().unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, "good");
        drop(held);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
