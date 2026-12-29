//! The login entry on Linux: a `.desktop` file in the autostart folder.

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

pub(super) fn add_at(path: &Path, entry: LoginEntry<'_>, exe: &Path) -> io::Result<()> {
    let text = format!(
        "[Desktop Entry]\nType=Application\nName={}\n{}Terminal=false\n\
         StartupNotify=false\n",
        entry.display_name,
        file::starting(exe, MINIMIZED_ARG)?,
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
    let exec = format!("{} {MINIMIZED_ARG}", file::quoted(exe)?);
    let Some(fixed) = file::with_value(&text, "Exec", &exec) else {
        return Ok(false);
    };
    let fixed = file::with_value(&fixed, "TryExec", &file::plain(exe)).unwrap_or(fixed);
    file::write(path, &fixed)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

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
        let program = file::value(&text, "TryExec").unwrap();
        assert!(Path::new(program).is_file(), "{program}");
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
