//! A running program as the matching sees it: its paths made comparable, and
//! which names are helpers and not games.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/game_activity.rs`.

use owncord_platform::programs::Program;

/// A process start time the OS would not give. It sorts after every known
/// start, and `find_with` turns it into the start already shown for the same
/// game, or "now".
pub(super) const UNKNOWN_START: u64 = u64::MAX;

pub(super) fn unix_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX - 1))
}

/// One running process, already normalised for matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Proc {
    /// Normalised executable path candidates: the command line's program and
    /// the OS-reported image path. Under Proton the first is the Windows path
    /// and the second is Wine's loader, so both are kept.
    pub(super) paths: Vec<String>,
    /// The whole command line, lower-cased with `\` turned into `/`.
    pub(super) cmdline: String,
    pub(super) started_at_ms: u64,
    /// The path to show and to hand back for a manual entry: the first raw
    /// path that is absolute, else the first one.
    pub(super) display: String,
}

impl Proc {
    pub(super) fn new(program: &Program) -> Self {
        let raw_paths = &program.paths;
        let mut paths: Vec<String> = Vec::new();
        for raw in raw_paths {
            let path = path_key(raw);
            if !path.is_empty() && !paths.contains(&path) {
                paths.push(path);
            }
        }
        let display = raw_paths
            .iter()
            .find(|raw| is_absolute(raw))
            .or_else(|| raw_paths.first())
            .map_or_else(String::new, |raw| clean_display(raw));
        Proc {
            paths,
            cmdline: normalize_cmdline(&program.command),
            started_at_ms: program.started_at_ms.unwrap_or(UNKNOWN_START),
            display,
        }
    }
}

/// A program path's comparison key: lower-case, `\` as `/`, and without a
/// leading drive (`z:`, `c:`) so a Proton command line matches the Linux path
/// it points at. Also without a `\\?\` prefix and Linux's ` (deleted)` suffix
/// on a replaced program. `C:\Games\a.exe` and `D:\Games\a.exe` are the same
/// program here on purpose.
#[must_use]
pub fn path_key(raw: &str) -> String {
    let lower = raw
        .trim()
        .trim_matches('"')
        .to_lowercase()
        .replace('\\', "/");
    let s = lower.strip_suffix(" (deleted)").unwrap_or(&lower);
    let s = s.strip_prefix("//?/").unwrap_or(s);
    match s.as_bytes() {
        [drive, b':', ..] if drive.is_ascii_alphabetic() => s.split_at(2).1.to_string(),
        _ => s.to_string(),
    }
}

/// Whether a raw path starts at a root: `/x`, `C:\x`, `\\server\x`.
pub(super) fn is_absolute(raw: &str) -> bool {
    let raw = raw.trim().trim_matches('"');
    matches!(raw.as_bytes(), [b'/' | b'\\', ..] | [_, b':', ..])
}

/// A raw path as the picker shows it: without quotes, a `\\?\` prefix or
/// Linux's ` (deleted)` suffix.
pub(super) fn clean_display(raw: &str) -> String {
    let s = raw.trim().trim_matches('"');
    let s = s.strip_suffix(" (deleted)").unwrap_or(s);
    s.strip_prefix("\\\\?\\").unwrap_or(s).to_string()
}

pub(super) fn normalize_cmdline(raw: &str) -> String {
    raw.to_lowercase().replace('\\', "/")
}

/// Last path segment.
pub(super) fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Programs that live in a game's folder but are not the game, matched as
/// plain substrings of the lower-case file name. Each is specific enough that a
/// real game's name does not contain it.
const HELPER_SUBSTRINGS: &[&str] = &[
    "crashreport",
    "crash_report",
    "crashhandler",
    "crash_handler",
    "crashpad",
    "crashsender",
    "crashmonitor",
    "unins",
    "vc_redist",
    "easyanticheat",
    "battleye",
    "dotnet",
    "directx",
    "dxsetup",
    "ue4prereq",
    "steamwebhelper",
    "steamerrorreporter",
    "unrealcefsubprocess",
    "bssndrpt",
    "qtwebengineprocess",
    "cefsharp.browsersubprocess",
];

/// Generic words that mark a helper only as a whole word of the file name
/// (`setup.exe`, `game_launcher.exe`, `BootstrapLauncher.exe`): the word must
/// end the name or be followed by a non-alphanumeric character. A game that
/// merely contains the letters inside a longer word is not dropped.
const HELPER_WORDS: &[&str] = &["launcher", "setup", "helper", "reporter", "redist"];

pub(super) fn has_word(name: &str, word: &str) -> bool {
    name.match_indices(word).any(|(at, _)| {
        name.get(at + word.len()..)
            .and_then(|rest| rest.chars().next())
            .is_none_or(|c| !c.is_alphanumeric())
    })
}

/// Whether a program's file name (lower-case) is a helper, not the game.
pub(super) fn is_helper(file_name: &str) -> bool {
    HELPER_SUBSTRINGS.iter().any(|m| file_name.contains(m))
        || HELPER_WORDS.iter().any(|w| has_word(file_name, w))
}
