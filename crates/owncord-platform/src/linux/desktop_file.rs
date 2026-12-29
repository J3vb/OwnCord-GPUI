//! Desktop entry files (`.desktop`): the `Exec` value's quoting and its way
//! back, and writing one. After J3vb/OwnCord
//! `Client/src-tauri/src/autostart_entry.rs` (AGPL-3.0).

use std::io;
use std::path::{Path, PathBuf};

/// `program` as the first argument of an `Exec` value: quoted, with `"`,
/// `` ` ``, `$` and `\` escaped for the argument and each backslash doubled
/// again for the string value; `%` doubled, or it reads as a field code.
///
/// # Errors
///
/// When an entry cannot name the path (not UTF-8, or a control character).
pub(crate) fn quoted(program: &Path) -> io::Result<String> {
    let path = program
        .to_str()
        .filter(|p| !p.chars().any(char::is_control))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "a desktop entry cannot name the app's path",
            )
        })?;
    let mut quoted = String::from("\"");
    for c in path.chars() {
        match c {
            '"' | '`' | '$' => {
                quoted.push_str("\\\\");
                quoted.push(c);
            }
            '\\' => quoted.push_str("\\\\\\\\"),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    Ok(quoted)
}

/// The lines that start `program` with `args`. `TryExec` makes the desktop
/// pass over the entry once the program is gone.
///
/// # Errors
///
/// As [`quoted`].
pub(crate) fn starting(program: &Path, args: &str) -> io::Result<String> {
    let exec = quoted(program)?;
    Ok(format!("TryExec={}\nExec={exec} {args}\n", plain(program)))
}

/// `program` as a `TryExec` value.
pub(crate) fn plain(program: &Path) -> String {
    program.to_string_lossy().replace('\\', "\\\\")
}

/// The program an `Exec` value starts, its escapes and quoting undone;
/// `None` when its quote is never closed.
pub(crate) fn program(exec: &str) -> Option<String> {
    let value = unescape(exec.trim_start_matches([' ', '\t']));
    let mut chars = value.chars();
    let mut out = String::new();
    if value.starts_with('"') {
        chars.next();
        loop {
            match chars.next()? {
                '"' => break,
                '\\' => out.push(chars.next()?),
                c => out.push(c),
            }
        }
    } else {
        out.extend(chars.take_while(|c| *c != ' ' && *c != '\t'));
    }
    Some(out.replace("%%", "%"))
}

/// A string value with `\s`, `\n`, `\t`, `\r` and `\\` undone.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => out.extend(['\\', other]),
            None => out.push('\\'),
        }
    }
    out
}

/// The value of `key` in the `[Desktop Entry]` group.
pub(crate) fn value<'a>(entry: &'a str, key: &str) -> Option<&'a str> {
    main_group(entry).find_map(|(_, line)| {
        let (k, v) = line.split_once('=')?;
        (k.trim() == key).then(|| v.trim())
    })
}

/// `entry` with the main group's value of `key` replaced; its other lines
/// stay. `None` when it has no such line.
pub(crate) fn with_value(entry: &str, key: &str, value: &str) -> Option<String> {
    let at = main_group(entry)
        .find(|(_, line)| line.split_once('=').is_some_and(|(k, _)| k.trim() == key))?
        .0;
    let new = format!("{key}={value}");
    let lines: Vec<&str> = entry
        .split('\n')
        .enumerate()
        .map(|(i, line)| if i == at { &*new } else { line })
        .collect();
    Some(lines.join("\n"))
}

/// The lines of the `[Desktop Entry]` group with their line numbers.
fn main_group(entry: &str) -> impl Iterator<Item = (usize, &str)> {
    let header = |line: &str| line.trim_start().starts_with('[');
    entry
        .split('\n')
        .enumerate()
        .skip_while(|(_, line)| line.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(move |(_, line)| !header(line))
}

/// Writes the entry in one step, so no reader sees half of it.
pub(crate) fn write(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("desktop.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Removes the entry; one that is not there counts as removed.
pub(crate) fn remove(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// The folder an XDG variable names, else `fallback` in the home folder.
pub(crate) fn xdg_dir(variable: &str, fallback: &[&str]) -> io::Result<PathBuf> {
    let abs = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    abs(variable)
        .or_else(|| abs("HOME").map(|home| fallback.iter().fold(home, |dir, part| dir.join(part))))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home directory"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_is_read_back_as_written() {
        for path in [
            "/opt/OwnCord.AppImage",
            "/home/u/My Apps/OwnCord.AppImage",
            "/a/b$c `d` \"e\"",
            "/a/b\\c",
            "/a/100%.AppImage",
        ] {
            let exec = format!("{} --minimized", quoted(Path::new(path)).unwrap());
            assert_eq!(program(&exec).as_deref(), Some(path), "{exec}");
        }
        assert_eq!(program("env A=1 /opt/x").as_deref(), Some("env"));
        assert_eq!(program("\"/never closed"), None);
        assert!(quoted(Path::new("/a/b\nExec=/bin/other")).is_err());
    }

    #[test]
    fn only_the_main_groups_exec_line_changes() {
        let entry = "[Desktop Entry]\nName=x\nExec=/old --minimized\n\
                     X-GNOME-Autostart-enabled=false\n[Desktop Action a]\nExec=/other\n";
        assert_eq!(value(entry, "Exec"), Some("/old --minimized"));
        assert_eq!(value(entry, "X-GNOME-Autostart-enabled"), Some("false"));
        let fixed = with_value(entry, "Exec", "/new").unwrap();
        assert_eq!(fixed, entry.replace("/old --minimized", "/new"));
        let without = "[Desktop Entry]\nName=x\n[Desktop Action a]\nExec=/other\n";
        assert_eq!(with_value(without, "Exec", "/new"), None);
    }
}
