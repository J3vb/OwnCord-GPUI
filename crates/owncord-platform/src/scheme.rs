//! Per-user registration of the `owncord-next://` handler (design note
//! `docs/architecture-notes/platform.md` section 3). The handler starts this
//! binary as `<exe> -- <url>` (DL-3). The current client's `owncord://` is
//! never touched (D-26).

use std::io;
use std::path::Path;

/// What registration did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    /// It was already registered for this binary.
    Unchanged,
    /// It was missing or pointed elsewhere and now points here.
    Written,
}

/// What to register.
#[derive(Debug, Clone, Copy)]
pub struct SchemeSpec<'a> {
    /// The URL scheme, without `://`.
    pub scheme: &'a str,
    /// The app id (`.desktop` file name, section 13).
    pub app_id: &'a str,
    /// The name shown in the OS.
    pub display_name: &'a str,
}

/// Registers the handler for the current user when it is missing or points
/// at another binary. Blocking (file and registry I/O): call it off the UI
/// thread.
///
/// # Errors
///
/// The OS error when the registration cannot be read or written.
pub fn register(spec: SchemeSpec<'_>, exe: &Path) -> io::Result<Registration> {
    imp::register(spec, exe)
}

#[cfg(target_os = "linux")]
pub(crate) use imp::launcher;

#[cfg(target_os = "linux")]
mod imp {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use super::{Registration, SchemeSpec};
    use crate::desktop_file as file;
    use crate::install::{InstallKind, kind_of};

    pub(super) fn register(spec: SchemeSpec<'_>, exe: &Path) -> io::Result<Registration> {
        let apps = file::xdg_dir("XDG_DATA_HOME", &[".local", "share"])?.join("applications");
        remove_first_entry(&apps, spec)?;
        let program = launcher(exe);
        if installed_entry_links(&system_dirs(), spec, &program) {
            // The package's own entry opens the links.
            file::remove(&apps.join(link_file(spec)))?;
            return Ok(Registration::Unchanged);
        }
        let written = write_link_entry(&apps, spec, &program)?;
        if needs_default(written, || default_handler(spec)) {
            set_default_handler(spec)?;
        }
        Ok(written)
    }

    /// The link entry's name. Not the app id's own: a user's entry hides the
    /// installed one of the same name, and with it the app's menu item.
    fn link_file(spec: SchemeSpec<'_>) -> String {
        format!("{}.link.desktop", spec.app_id)
    }

    fn mime_type(spec: SchemeSpec<'_>) -> String {
        format!("x-scheme-handler/{}", spec.scheme)
    }

    /// Whether `entry` opens the scheme's links.
    fn links(entry: &str, spec: SchemeSpec<'_>) -> bool {
        let wanted = mime_type(spec);
        file::value(entry, "MimeType").is_some_and(|v| v.split(';').any(|m| m == wanted))
    }

    /// Removes the entry that earlier builds wrote under the app id's own
    /// name. A menu entry someone made there shows, so it stays.
    pub(super) fn remove_first_entry(apps: &Path, spec: SchemeSpec<'_>) -> io::Result<()> {
        let path = apps.join(format!("{}.desktop", spec.app_id));
        match std::fs::read_to_string(&path) {
            Ok(old) if links(&old, spec) && file::value(&old, "NoDisplay") == Some("true") => {
                file::remove(&path)
            }
            _ => Ok(()),
        }
    }

    /// The system's data folders.
    fn system_dirs() -> Vec<PathBuf> {
        let dirs = std::env::var_os("XDG_DATA_DIRS").filter(|v| !v.is_empty());
        let dirs = dirs.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        std::env::split_paths(&dirs)
            .filter(|p| p.is_absolute())
            .collect()
    }

    /// Whether an installed entry opens the links with `program`: this is
    /// the installed app then, not a second copy of it.
    pub(super) fn installed_entry_links(
        dirs: &[PathBuf],
        spec: SchemeSpec<'_>,
        program: &Path,
    ) -> bool {
        let starts_this = |exec: &str| {
            file::program(exec).is_some_and(|p| {
                Path::new(&p) == program
                    || (!p.contains('/') && Some(p.as_ref()) == program.file_name())
            })
        };
        dirs.iter().any(|dir| {
            let path = dir
                .join("applications")
                .join(format!("{}.desktop", spec.app_id));
            std::fs::read_to_string(path).is_ok_and(|entry| {
                links(&entry, spec) && file::value(&entry, "Exec").is_some_and(starts_this)
            })
        })
    }

    /// The AppImage file when running from one (its mount path changes per
    /// run), else the binary.
    pub(crate) fn launcher(exe: &Path) -> PathBuf {
        started_by(kind_of(exe), exe)
    }

    /// What starts `exe`, which was installed as `kind`.
    pub(super) fn started_by(kind: InstallKind, exe: &Path) -> PathBuf {
        match kind {
            InstallKind::AppImage(image) => image,
            _ => exe.to_path_buf(),
        }
    }

    pub(super) fn link_entry(spec: SchemeSpec<'_>, exe: &Path) -> io::Result<String> {
        Ok(format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={program} -- %u\n\
             NoDisplay=true\nTerminal=false\nMimeType={mime};\n",
            name = spec.display_name,
            program = file::quoted(exe)?,
            mime = mime_type(spec),
        ))
    }

    pub(super) fn write_link_entry(
        apps: &Path,
        spec: SchemeSpec<'_>,
        exe: &Path,
    ) -> io::Result<Registration> {
        let path = apps.join(link_file(spec));
        let text = link_entry(spec, exe)?;
        if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
            return Ok(Registration::Unchanged);
        }
        file::write(&path, &text)?;
        Ok(Registration::Written)
    }

    /// Whether the links still need our entry named as what opens them: once
    /// it is new, and as long as nothing opens them. What the user picked
    /// instead stays.
    pub(super) fn needs_default(
        written: Registration,
        now: impl FnOnce() -> Option<String>,
    ) -> bool {
        written == Registration::Written || now().is_some_and(|entry| entry.trim().is_empty())
    }

    /// The entry that opens the links now, empty when there is none; `None`
    /// when that could not be asked.
    fn default_handler(spec: SchemeSpec<'_>) -> Option<String> {
        let answer = Command::new("xdg-mime")
            .args(["query", "default"])
            .arg(mime_type(spec))
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let entry = String::from_utf8_lossy(&answer.stdout).into_owned();
        answer.status.success().then_some(entry)
    }

    /// `xdg-mime default <file> x-scheme-handler/<scheme>`, run directly (no
    /// shell, OPN-2).
    fn set_default_handler(spec: SchemeSpec<'_>) -> io::Result<()> {
        let status = Command::new("xdg-mime")
            .arg("default")
            .arg(link_file(spec))
            .arg(mime_type(spec))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other("xdg-mime default failed"))
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::io;
    use std::path::Path;

    use windows_registry::CURRENT_USER;

    use super::{Registration, SchemeSpec};

    pub(super) fn register(spec: SchemeSpec<'_>, exe: &Path) -> io::Result<Registration> {
        let command = format!("\"{}\" -- \"%1\"", exe.display());
        let base = format!(r"Software\Classes\{}", spec.scheme);
        let current = CURRENT_USER
            .open(format!(r"{base}\shell\open\command"))
            .and_then(|k| k.get_string(""));
        if current.is_ok_and(|c| c == command) {
            return Ok(Registration::Unchanged);
        }
        let to_io = io::Error::from;
        let root = CURRENT_USER.create(&base).map_err(to_io)?;
        root.set_string("", format!("URL:{}", spec.display_name))
            .map_err(to_io)?;
        root.set_string("URL Protocol", "").map_err(to_io)?;
        CURRENT_USER
            .create(format!(r"{base}\shell\open\command"))
            .and_then(|k| k.set_string("", &command))
            .map_err(to_io)?;
        Ok(Registration::Written)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::imp::{
        installed_entry_links, link_entry, needs_default, remove_first_entry, started_by,
        write_link_entry,
    };
    use super::*;
    use crate::install::linux_kind;

    const SPEC: SchemeSpec<'static> = SchemeSpec {
        scheme: "owncord-next",
        app_id: "com.owncord.native",
        display_name: "OwnCord (Native)",
    };

    #[test]
    fn the_entry_passes_the_url_after_the_separator_and_quotes_the_path() {
        let text = link_entry(SPEC, Path::new("/opt/Own Cord/$bin%\\x")).unwrap();
        // `\$` and `\\` after argument quoting, then each `\` doubled for
        // the string value.
        assert!(
            text.contains(r#"Exec="/opt/Own Cord/\\$bin%%\\\\x" -- %u"#),
            "{text}"
        );
        assert!(text.contains("MimeType=x-scheme-handler/owncord-next;\n"));
        assert!(!text.contains("owncord;"));
    }

    #[test]
    fn writing_is_skipped_when_the_entry_already_points_here() {
        let dir = std::env::temp_dir().join(format!("oc-scheme-{}", std::process::id()));
        let write = |exe: &str| write_link_entry(&dir, SPEC, Path::new(exe)).unwrap();
        assert_eq!(write("/usr/bin/owncord-native"), Registration::Written);
        assert_eq!(write("/usr/bin/owncord-native"), Registration::Unchanged);
        assert_eq!(write("/elsewhere/owncord-native"), Registration::Written);
        assert!(
            !dir.join("com.owncord.native.desktop").exists(),
            "it would hide the installed app from the menu"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A terminal that is an AppImage hands its own variables to what is
    /// started in it: the links, the start at login and a restart still
    /// start this app.
    #[test]
    fn another_appimage_is_not_what_starts_this_app() {
        let dir = std::env::temp_dir().join(format!("oc-launcher-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let image = dir.join("Some.AppImage");
        std::fs::write(&image, "x").unwrap();
        let mount = Path::new("/tmp/.mount_SomeAb12");
        let started_by = |exe: &str| {
            let (exe, image) = (Path::new(exe), Some(image.clone()));
            started_by(linux_kind(exe, image, Some(mount.to_path_buf())), exe)
        };
        let ours = "/usr/bin/owncord-native";
        assert_eq!(started_by(ours), Path::new(ours));
        assert_eq!(
            started_by("/tmp/.mount_SomeAb12/usr/bin/owncord-native"),
            image
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Naming our entry can fail at the start that writes it: it is tried
    /// again while nothing opens the links, and never over another app.
    #[test]
    fn links_nothing_opens_get_our_entry_at_a_later_start() {
        let now = |entry: Option<&str>| {
            let entry = entry.map(str::to_owned);
            needs_default(Registration::Unchanged, || entry)
        };
        assert!(needs_default(Registration::Written, || None));
        assert!(now(Some("\n")));
        assert!(!now(Some("com.owncord.native.link.desktop\n")));
        assert!(!now(Some("another.desktop\n")));
        assert!(!now(None), "could not be asked");
    }

    /// The hidden entry of earlier builds goes; a menu entry stays.
    #[test]
    fn only_the_hidden_entry_of_earlier_builds_is_removed() {
        let dir = std::env::temp_dir().join(format!("oc-scheme-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("com.owncord.native.desktop");
        let hidden = link_entry(SPEC, Path::new("/old/owncord-native")).unwrap();
        std::fs::write(&path, hidden.replace("NoDisplay=true\n", "")).unwrap();
        remove_first_entry(&dir, SPEC).unwrap();
        assert!(path.exists());
        std::fs::write(&path, &hidden).unwrap();
        remove_first_entry(&dir, SPEC).unwrap();
        assert!(!path.exists());
        remove_first_entry(&dir, SPEC).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The installed app leaves the links to its package's entry; a copy
    /// started from elsewhere does not.
    #[test]
    fn the_installed_app_uses_its_packages_entry() {
        let dir = std::env::temp_dir().join(format!("oc-scheme-pkg-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("applications")).unwrap();
        let path = dir.join("applications/com.owncord.native.desktop");
        let dirs = [dir.clone()];
        let installed = |program: &str| installed_entry_links(&dirs, SPEC, Path::new(program));
        assert!(!installed("/usr/bin/owncord-native"));
        let entry = "[Desktop Entry]\nExec=owncord-native -- %u\n";
        std::fs::write(&path, entry).unwrap();
        assert!(!installed("/usr/bin/owncord-native"), "no links in it");
        let entry = format!("{entry}MimeType=x-scheme-handler/owncord-next;\n");
        std::fs::write(&path, entry).unwrap();
        assert!(installed("/usr/bin/owncord-native"));
        assert!(!installed("/home/u/OwnCord.AppImage"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
