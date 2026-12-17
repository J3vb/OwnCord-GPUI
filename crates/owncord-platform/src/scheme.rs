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
mod imp {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use super::{Registration, SchemeSpec};

    pub(super) fn register(spec: SchemeSpec<'_>, exe: &Path) -> io::Result<Registration> {
        let apps = applications_dir()?;
        let written = write_desktop_entry(&apps, spec, &launcher(exe))?;
        if written == Registration::Written {
            set_default_handler(spec)?;
        }
        Ok(written)
    }

    /// `$XDG_DATA_HOME/applications`, else `~/.local/share/applications`.
    fn applications_dir() -> io::Result<PathBuf> {
        let abs = |v: std::ffi::OsString| Some(PathBuf::from(v)).filter(|p| p.is_absolute());
        std::env::var_os("XDG_DATA_HOME")
            .and_then(abs)
            .or_else(|| {
                std::env::var_os("HOME")
                    .and_then(abs)
                    .map(|h| h.join(".local").join("share"))
            })
            .map(|d| d.join("applications"))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no data directory"))
    }

    /// The AppImage file when running from one (its mount path changes per
    /// run), else the binary.
    fn launcher(exe: &Path) -> PathBuf {
        std::env::var_os("APPIMAGE")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_file())
            .unwrap_or_else(|| exe.to_path_buf())
    }

    /// The `.desktop` entry text. The `Exec` path is quoted per the Desktop
    /// Entry spec (`"`, `` ` ``, `$` and `\` escaped; `%` doubled).
    pub(super) fn desktop_entry(spec: SchemeSpec<'_>, exe: &Path) -> String {
        let mut quoted = String::from("\"");
        for c in exe.to_string_lossy().chars() {
            match c {
                // Escaped once for the quoted argument (`\"`, `\\`), then
                // the backslash again for the string value.
                '"' | '`' | '$' => {
                    quoted.push_str("\\\\");
                    quoted.push(c);
                }
                '\\' => quoted.push_str("\\\\\\\\"),
                '%' => quoted.push_str("%%"),
                '\n' | '\r' => {}
                c => quoted.push(c),
            }
        }
        quoted.push('"');
        format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={quoted} -- %u\n\
             NoDisplay=true\nTerminal=false\nMimeType=x-scheme-handler/{scheme};\n\
             StartupWMClass={id}\n",
            name = spec.display_name,
            scheme = spec.scheme,
            id = spec.app_id,
        )
    }

    pub(super) fn write_desktop_entry(
        apps: &Path,
        spec: SchemeSpec<'_>,
        exe: &Path,
    ) -> io::Result<Registration> {
        let path = apps.join(format!("{}.desktop", spec.app_id));
        let text = desktop_entry(spec, exe);
        if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
            return Ok(Registration::Unchanged);
        }
        std::fs::create_dir_all(apps)?;
        let tmp = apps.join(format!(".{}.desktop.tmp", spec.app_id));
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &path)?;
        Ok(Registration::Written)
    }

    /// `xdg-mime default <id>.desktop x-scheme-handler/<scheme>`, run
    /// directly (no shell, OPN-2).
    fn set_default_handler(spec: SchemeSpec<'_>) -> io::Result<()> {
        let status = Command::new("xdg-mime")
            .arg("default")
            .arg(format!("{}.desktop", spec.app_id))
            .arg(format!("x-scheme-handler/{}", spec.scheme))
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
        // Toasts from an unpackaged app show under this id's name (D-40).
        let app_id = format!(r"Software\Classes\AppUserModelId\{}", spec.app_id);
        let named = CURRENT_USER
            .open(&app_id)
            .and_then(|k| k.get_string("DisplayName"));
        if !named.is_ok_and(|n| n == spec.display_name) {
            CURRENT_USER
                .create(&app_id)
                .and_then(|k| k.set_string("DisplayName", spec.display_name))
                .map_err(io::Error::from)?;
        }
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
    use super::imp::{desktop_entry, write_desktop_entry};
    use super::*;

    const SPEC: SchemeSpec<'static> = SchemeSpec {
        scheme: "owncord-next",
        app_id: "com.owncord.native",
        display_name: "OwnCord (Native)",
    };

    #[test]
    fn the_entry_passes_the_url_after_the_separator_and_quotes_the_path() {
        let text = desktop_entry(SPEC, Path::new("/opt/Own Cord/$bin%\\x"));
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
        let exe = Path::new("/usr/bin/owncord-native");
        assert_eq!(
            write_desktop_entry(&dir, SPEC, exe).unwrap(),
            Registration::Written
        );
        assert_eq!(
            write_desktop_entry(&dir, SPEC, exe).unwrap(),
            Registration::Unchanged
        );
        assert_eq!(
            write_desktop_entry(&dir, SPEC, Path::new("/elsewhere/owncord-native")).unwrap(),
            Registration::Written
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
