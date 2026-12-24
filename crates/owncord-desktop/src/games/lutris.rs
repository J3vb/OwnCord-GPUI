//! Lutris: its game configs, and the names that are launchers and not games.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/game_activity/wine.rs`.

use std::fs;
use std::path::{Path, PathBuf};

use super::launchers::{game_dirs, read_capped};
use super::libraries::GameDir;
use super::wine::{MAX_CONFIG_BYTES, split_quoted};
use super::{GameSource, path_key};

/// The parts of a Lutris game config this module reads.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct LutrisConfig {
    pub name: Option<String>,
    pub exe: Option<String>,
    pub prefix: Option<String>,
    pub working_dir: Option<String>,
}

/// A YAML scalar: single- or double-quoted, or plain (cut at ` #`).
fn yaml_scalar(raw: &str) -> String {
    let raw = raw.trim();
    if let Some(inner) = raw.strip_prefix('\'') {
        let mut out = String::new();
        let mut chars = inner.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    out.push('\'');
                    chars.next();
                } else {
                    break;
                }
            } else {
                out.push(c);
            }
        }
        return out;
    }
    if raw.starts_with('"') {
        return split_quoted(raw).map_or_else(String::new, |(body, _)| unescape_yaml(body));
    }
    raw.split(" #").next().unwrap_or("").trim().to_string()
}

/// Escapes in a double-quoted YAML string that matter for paths and titles.
fn unescape_yaml(body: &str) -> String {
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// Read a Lutris `games/*.yml`: top-level `name:`, and `exe:`, `prefix:` and
/// `working_dir:` among the children of the top-level `game:` block. No YAML
/// library; anything else is ignored.
pub(super) fn parse_lutris_config(text: &str) -> LutrisConfig {
    let mut config = LutrisConfig::default();
    let mut in_game = false;
    let mut child_indent: Option<usize> = None;
    for line in text.lines() {
        let line = line.trim_end();
        let content = line.trim_start();
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        let indent = line.len() - content.len();
        let Some((key, value)) = content.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if indent == 0 {
            in_game = key == "game" && value.is_empty();
            child_indent = None;
            if key == "name" {
                config.name = Some(yaml_scalar(value)).filter(|n| !n.is_empty());
            }
        } else if in_game && *child_indent.get_or_insert(indent) == indent {
            let slot = match key {
                "exe" => &mut config.exe,
                "prefix" => &mut config.prefix,
                "working_dir" => &mut config.working_dir,
                _ => continue,
            };
            *slot = Some(yaml_scalar(value)).filter(|v| !v.is_empty());
        }
    }
    config
}

/// Executable file names (lower-case) of store launchers: their games are
/// found through the Wine prefix, and the launcher itself must never show as
/// "Playing".
const LAUNCHER_EXES: &[&str] = &[
    "battle.net.exe",
    "battle.net launcher.exe",
    "epicgameslauncher.exe",
    "galaxyclient.exe",
    "upc.exe",
    "ubisoftconnect.exe",
    "eadesktop.exe",
    "origin.exe",
    "riotclientservices.exe",
    "steam.exe",
    "rockstarlauncher.exe",
];

/// Launcher display names (lower-case) matched as the whole name or as its
/// first words (`Battle.net Launcher`), never as a substring of another word.
const LAUNCHER_NAME_PREFIXES: &[&str] = &[
    "battle.net",
    "epic games store",
    "epic games launcher",
    "gog galaxy",
    "ubisoft connect",
    "ea app",
    "ea desktop",
    "riot client",
    "rockstar games launcher",
];

/// Launcher display names matched only when the whole name is equal.
const LAUNCHER_NAME_EXACT: &[&str] = &["origin", "steam"];

/// Whether an executable's file name is a store launcher's.
pub(super) fn is_launcher_exe(file_name: &str) -> bool {
    LAUNCHER_EXES.contains(&file_name.trim().to_lowercase().as_str())
}

/// Whether a game's display name is a store launcher's.
pub(super) fn is_launcher_name(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    LAUNCHER_NAME_EXACT.contains(&lower.as_str())
        || LAUNCHER_NAME_PREFIXES.iter().any(|p| {
            lower
                .strip_prefix(p)
                .is_some_and(|rest| rest.chars().next().is_none_or(|c| !c.is_alphanumeric()))
        })
}

/// The folder part of a path in either separator style.
fn parent_of(path: &str) -> Option<&str> {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed.rsplit_once(['/', '\\']).map(|(folder, _)| folder)
}

/// The last segment of a path in either separator style.
fn file_of(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
}

/// Expand a leading `~/` against `home`.
fn expand_home(path: &str, home: &Path) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(path),
    }
}

/// The direct game entry of a Lutris config: needs a `name` and an `exe`, and
/// is skipped for a store launcher. Its folder is `working_dir` or the exe's
/// folder.
pub(super) fn lutris_games(config: &LutrisConfig, home: &Path) -> Vec<GameDir> {
    let (Some(name), Some(exe)) = (&config.name, &config.exe) else {
        return Vec::new();
    };
    if is_launcher_exe(file_of(exe)) || is_launcher_name(name) {
        return Vec::new();
    }
    let roots: Vec<String> = config
        .prefix
        .iter()
        .map(|p| path_key(&expand_home(p, home).to_string_lossy()))
        .map(|p| p.trim_end_matches('/').to_string())
        .collect();
    // Matching compares executable paths, so the exe's own folder always
    // counts; a working_dir elsewhere (a sibling `Ship/`) is added beside it.
    let mut games = Vec::new();
    for dir in parent_of(exe)
        .into_iter()
        .chain(config.working_dir.as_deref())
    {
        for game in game_dirs(name, GameSource::Lutris, dir, &roots) {
            if !games.contains(&game) {
                games.push(game);
            }
        }
    }
    games
}

/// Every Lutris game config in the given folders: the direct games and the Wine
/// prefixes the configs name.
pub(super) fn read_lutris(dirs: &[PathBuf], home: &Path) -> (Vec<GameDir>, Vec<PathBuf>) {
    let mut games = Vec::new();
    let mut prefixes = Vec::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.extension().is_some_and(|x| {
                    x.eq_ignore_ascii_case("yml") || x.eq_ignore_ascii_case("yaml")
                })
            })
            .collect();
        files.sort();
        for file in files {
            let Some(text) = read_capped(&file, MAX_CONFIG_BYTES) else {
                continue;
            };
            let config = parse_lutris_config(&text);
            if let Some(prefix) = &config.prefix {
                prefixes.push(expand_home(prefix, home));
            }
            games.extend(lutris_games(&config, home));
        }
    }
    (games, prefixes)
}

/// Lutris's game-config folders under a home folder: native and Flatpak, data
/// and config.
pub(super) fn lutris_dirs(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".local/share/lutris/games"),
        home.join(".config/lutris/games"),
        home.join(".var/app/net.lutris.Lutris/data/lutris/games"),
        home.join(".var/app/net.lutris.Lutris/config/lutris/games"),
    ]
}
