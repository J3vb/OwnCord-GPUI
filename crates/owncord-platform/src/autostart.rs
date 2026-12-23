//! Starting the app when the user signs in to the computer (D-360): a value
//! under the user's `Run` key on Windows, an entry in the autostart folder
//! on Linux. The state is the system's: it is read back, never remembered.

use std::io;
use std::path::Path;

/// What the login entry passes along: this start came from the system, not
/// from the user.
pub const MINIMIZED_ARG: &str = "--minimized";

/// Whose login entry it is.
#[derive(Debug, Clone, Copy)]
pub struct LoginEntry<'a> {
    /// The app id: the Linux entry's file name.
    pub app_id: &'a str,
    /// The name the system shows for it.
    pub display_name: &'a str,
    /// The Windows value's name.
    pub value_name: &'a str,
}

/// Whether the app starts at login. An entry that the user turned off with
/// the system's own tools counts as off. Blocking, like the others here.
///
/// # Errors
///
/// The OS error when the entry cannot be read.
pub fn is_on(entry: LoginEntry<'_>) -> io::Result<bool> {
    imp::is_on(entry)
}

/// Writes the entry for `exe`, or removes it.
///
/// # Errors
///
/// The OS error when the system refuses the change.
pub fn set(entry: LoginEntry<'_>, exe: &Path, on: bool) -> io::Result<()> {
    if on {
        imp::add(entry, exe)
    } else {
        imp::remove(entry)
    }
}

/// Points an entry whose program is gone (an app that was moved or replaced)
/// at `exe`; returns whether it did. An entry that still starts something is
/// the user's own, and none is ever made here.
///
/// # Errors
///
/// The OS error when the entry cannot be read or written.
pub fn repair(entry: LoginEntry<'_>, exe: &Path) -> io::Result<bool> {
    imp::repair(entry, exe)
}

#[cfg(target_os = "linux")]
mod imp {
    use std::io;
    use std::path::{Path, PathBuf};

    use super::{LoginEntry, MINIMIZED_ARG};
    use crate::desktop_file as file;
    use crate::scheme::launcher;

    fn path(entry: LoginEntry<'_>) -> io::Result<PathBuf> {
        let config = file::xdg_dir("XDG_CONFIG_HOME", &[".config"])?;
        Ok(config
            .join("autostart")
            .join(format!("{}.desktop", entry.app_id)))
    }

    pub(super) fn is_on(entry: LoginEntry<'_>) -> io::Result<bool> {
        is_on_at(&path(entry)?)
    }

    pub(super) fn add(entry: LoginEntry<'_>, exe: &Path) -> io::Result<()> {
        add_at(&path(entry)?, entry, &launcher(exe))
    }

    pub(super) fn remove(entry: LoginEntry<'_>) -> io::Result<()> {
        file::remove(&path(entry)?)
    }

    pub(super) fn repair(entry: LoginEntry<'_>, exe: &Path) -> io::Result<bool> {
        repair_at(&path(entry)?, &launcher(exe))
    }

    fn read(path: &Path) -> io::Result<Option<String>> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub(super) fn is_on_at(path: &Path) -> io::Result<bool> {
        Ok(read(path)?.is_some_and(|text| {
            file::value(&text, "Exec").is_some()
                && file::value(&text, "Hidden") != Some("true")
                && file::value(&text, "X-GNOME-Autostart-enabled") != Some("false")
        }))
    }

    fn exec(exe: &Path) -> io::Result<String> {
        Ok(format!("{} {MINIMIZED_ARG}", file::quoted(exe)?))
    }

    pub(super) fn add_at(path: &Path, entry: LoginEntry<'_>, exe: &Path) -> io::Result<()> {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={}\nExec={}\nTerminal=false\n\
             StartupNotify=false\n",
            entry.display_name,
            exec(exe)?,
        );
        file::write(path, &text)
    }

    pub(super) fn repair_at(path: &Path, exe: &Path) -> io::Result<bool> {
        // A link belongs to whatever manages the user's settings files.
        let linked = std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink());
        let Some(text) = read(path)?.filter(|_| !linked) else {
            return Ok(false);
        };
        let gone = |value: &str| match file::program(value) {
            // A plain name (`env`, a program on `PATH`) counts as there.
            Some(program) => program.starts_with('/') && !Path::new(&program).is_file(),
            None => true,
        };
        if !file::value(&text, "Exec").is_some_and(gone) {
            return Ok(false);
        }
        let Some(fixed) = file::with_exec(&text, &exec(exe)?) else {
            return Ok(false);
        };
        file::write(path, &fixed)?;
        Ok(true)
    }
}

#[cfg(windows)]
mod imp {
    use std::io;
    use std::path::Path;

    use windows_registry::CURRENT_USER;

    use super::{LoginEntry, MINIMIZED_ARG};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    /// Where Task Manager and Settings note the entries the user turned off.
    const APPROVED: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

    /// `ERROR_FILE_NOT_FOUND` as an HRESULT: no such key or value.
    const NOT_FOUND: i32 = 0x8007_0002_u32.cast_signed();

    fn missing_is_none<T>(r: windows_registry::Result<T>) -> io::Result<Option<T>> {
        match r {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.code().0 == NOT_FOUND => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn command(entry: LoginEntry<'_>) -> io::Result<Option<String>> {
        missing_is_none(
            CURRENT_USER
                .open(RUN)
                .and_then(|k| k.get_string(entry.value_name)),
        )
    }

    /// Whether the user turned the entry off in Windows' own list: the first
    /// byte of its mark is odd then.
    fn turned_off(entry: LoginEntry<'_>) -> bool {
        CURRENT_USER
            .open(APPROVED)
            .and_then(|k| k.get_value(entry.value_name))
            .is_ok_and(|mark| mark.first().is_some_and(|b| b & 1 == 1))
    }

    pub(super) fn is_on(entry: LoginEntry<'_>) -> io::Result<bool> {
        Ok(command(entry)?.is_some() && !turned_off(entry))
    }

    pub(super) fn line(exe: &Path) -> String {
        format!("\"{}\" {MINIMIZED_ARG}", exe.display())
    }

    fn write(entry: LoginEntry<'_>, exe: &Path) -> io::Result<()> {
        CURRENT_USER
            .create(RUN)
            .and_then(|k| k.set_string(entry.value_name, line(exe)))
            .map_err(io::Error::from)
    }

    fn remove_value(key: &str, name: &str) -> io::Result<()> {
        missing_is_none(
            CURRENT_USER
                .options()
                .read()
                .write()
                .open(key)
                .and_then(|k| k.remove_value(name)),
        )
        .map(|_| ())
    }

    pub(super) fn add(entry: LoginEntry<'_>, exe: &Path) -> io::Result<()> {
        write(entry, exe)?;
        remove_value(APPROVED, entry.value_name)
    }

    pub(super) fn remove(entry: LoginEntry<'_>) -> io::Result<()> {
        remove_value(RUN, entry.value_name)?;
        remove_value(APPROVED, entry.value_name)
    }

    /// The program a command we wrote starts; `None` for any other.
    pub(super) fn program(command: &str) -> Option<&str> {
        command.strip_prefix('"')?.split_once('"').map(|(p, _)| p)
    }

    pub(super) fn repair(entry: LoginEntry<'_>, exe: &Path) -> io::Result<bool> {
        let gone = command(entry)?
            .as_deref()
            .and_then(program)
            .is_some_and(|p| !Path::new(p).is_file());
        if gone {
            write(entry, exe)?;
        }
        Ok(gone)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// On the real registry, under a name of its own.
    #[test]
    fn the_run_value_is_written_read_back_repaired_and_removed() {
        let name = format!("OwnCordNativeTest{}", std::process::id());
        let entry = LoginEntry {
            app_id: "com.owncord.native.test",
            display_name: "OwnCord test",
            value_name: &name,
        };
        assert!(!is_on(entry).unwrap());
        assert!(!repair(entry, Path::new(r"C:\new.exe")).unwrap());
        assert!(!is_on(entry).unwrap(), "a repair makes no entry");

        set(entry, Path::new(r"C:\gone\Own Cord.exe"), true).unwrap();
        assert!(is_on(entry).unwrap());
        let here = std::env::current_exe().unwrap();
        assert!(repair(entry, &here).unwrap());
        assert!(!repair(entry, Path::new(r"C:\other.exe")).unwrap());

        set(entry, &here, false).unwrap();
        assert!(!is_on(entry).unwrap());
        set(entry, &here, false).unwrap();
    }

    #[test]
    fn the_command_quotes_the_path() {
        let line = imp::line(Path::new(r"C:\Own Cord\a.exe"));
        assert_eq!(line, r#""C:\Own Cord\a.exe" --minimized"#);
        assert_eq!(imp::program(&line), Some(r"C:\Own Cord\a.exe"));
        assert_eq!(imp::program("cmd /c x"), None);
    }
}

#[cfg(all(test, target_os = "linux"))]
#[expect(clippy::unwrap_used, reason = "test helpers")]
mod tests {
    use std::path::PathBuf;

    use super::imp::{add_at, is_on_at, repair_at};
    use super::*;

    const ENTRY: LoginEntry<'static> = LoginEntry {
        app_id: "com.owncord.native",
        display_name: "OwnCord (Native)",
        value_name: "OwnCordNative",
    };

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> (Self, PathBuf) {
            let dir =
                std::env::temp_dir().join(format!("oc-autostart-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let entry = dir.join("autostart").join("app.desktop");
            (Self(dir), entry)
        }

        fn program(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, "").unwrap();
            path
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    #[test]
    fn an_entry_turned_off_by_the_desktop_reads_as_off() {
        let (dir, path) = Dir::new("off");
        assert!(!is_on_at(&path).unwrap());
        add_at(&path, ENTRY, &dir.program("app")).unwrap();
        assert!(is_on_at(&path).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("/app\" --minimized\n"), "{text}");
        for off in ["Hidden=true\n", "X-GNOME-Autostart-enabled=false\n"] {
            std::fs::write(&path, format!("{text}{off}")).unwrap();
            assert!(!is_on_at(&path).unwrap(), "{off}");
        }
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(is_on_at(&path).is_err(), "not readable is not off");
    }

    /// Only an entry whose program is gone is pointed here; its other lines
    /// stay, and no entry is made.
    #[test]
    fn a_repair_touches_only_an_entry_whose_program_is_gone() {
        let (dir, path) = Dir::new("repair");
        let (old, new) = (dir.program("Old App.AppImage"), dir.program("new.AppImage"));
        assert!(!repair_at(&path, &new).unwrap());
        assert!(!path.exists());

        add_at(&path, ENTRY, &old).unwrap();
        assert!(
            !repair_at(&path, &new).unwrap(),
            "it still starts something"
        );
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str("X-GNOME-Autostart-enabled=false\n");
        std::fs::write(&path, &text).unwrap();
        std::fs::remove_file(&old).unwrap();
        assert!(repair_at(&path, &new).unwrap());
        let fixed = std::fs::read_to_string(&path).unwrap();
        assert_eq!(fixed, text.replace("Old App.AppImage", "new.AppImage"));
        assert!(!repair_at(&path, &old).unwrap());

        let edited = "[Desktop Entry]\nExec=env A=1 /gone --minimized\n";
        std::fs::write(&path, edited).unwrap();
        assert!(!repair_at(&path, &new).unwrap(), "the user's own command");
    }

    #[test]
    fn a_linked_entry_is_not_repaired() {
        let (dir, path) = Dir::new("link");
        let managed = dir.0.join("managed.desktop");
        std::fs::write(&managed, "[Desktop Entry]\nExec=/gone\n").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&managed, &path).unwrap();
        assert!(!repair_at(&path, &dir.program("app")).unwrap());
    }
}
