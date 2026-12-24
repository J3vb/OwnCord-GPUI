//! The login entry on Windows: a value under the user's `Run` key.

use std::io;
use std::path::Path;

use windows_registry::CURRENT_USER;

use super::{LoginEntry, MINIMIZED_ARG};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Task Manager and Settings note the entries the user turned off.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{line, program};
    use crate::autostart::{LoginEntry, is_on, repair, set};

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
        let line = line(Path::new(r"C:\Own Cord\a.exe"));
        assert_eq!(line, r#""C:\Own Cord\a.exe" --minimized"#);
        assert_eq!(program(&line), Some(r"C:\Own Cord\a.exe"));
        assert_eq!(program("cmd /c x"), None);
    }
}
