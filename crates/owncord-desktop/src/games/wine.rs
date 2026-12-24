//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/game_activity/wine.rs`.
//!
//! Wine prefixes, where Epic, GOG Galaxy and Battle.net run on Linux
//! through Lutris, Heroic, Bottles or plain Wine.
//!
//! Pure readers over a home folder or a prefix folder, like the rest of the
//! module.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use owncord_platform::launchers::RegKey;
use serde_json::Value;

use super::epic::read_epic_raw;
use super::launchers::{game_dirs, is_game_registry_key, read_capped, registry_games};
use super::libraries::GameDir;
use super::{GameSource, path_key};

/// The most Wine prefixes scanned.
const MAX_PREFIXES: usize = 64;
/// The biggest `system.reg` read.
const MAX_REG_BYTES: u64 = 16 * 1024 * 1024;
/// The biggest Heroic or Lutris config file read.
pub(super) const MAX_CONFIG_BYTES: u64 = 4 * 1024 * 1024;

// -- Wine registry ------------------------------------------------------------------

/// Decode a Wine registry string body: `\\` is `\`, `\"` is `"`, and `\xHHHH`
/// is one UTF-16 code unit (how Wine writes non-ASCII). Any other escape keeps
/// the character after the backslash.
fn unescape_reg(body: &str) -> String {
    let mut units: Vec<u16> = Vec::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            let mut buf = [0u16; 2];
            units.extend_from_slice(c.encode_utf16(&mut buf));
            continue;
        }
        match chars.next() {
            Some('x') => {
                let mut digits = String::new();
                while digits.len() < 4 {
                    match chars.peek() {
                        Some(h) if h.is_ascii_hexdigit() => {
                            digits.push(*h);
                            chars.next();
                        }
                        _ => break,
                    }
                }
                if let Ok(unit) = u16::from_str_radix(&digits, 16) {
                    units.push(unit);
                }
            }
            Some(other) => {
                let mut buf = [0u16; 2];
                units.extend_from_slice(other.encode_utf16(&mut buf));
            }
            None => {}
        }
    }
    String::from_utf16_lossy(&units)
}

/// Split `"..."` off the front of `text`: the raw body (escapes intact) and
/// what follows the closing quote. `None` if `text` does not start with a quote
/// or the string never closes.
pub(super) fn split_quoted(text: &str) -> Option<(&str, &str)> {
    let inner = text.strip_prefix('"')?;
    let mut escaped = false;
    for (at, c) in inner.char_indices() {
        match (escaped, c) {
            (true, _) => escaped = false,
            (false, '\\') => escaped = true,
            (false, '"') => {
                let (body, rest) = inner.split_at(at);
                return Some((body, rest.strip_prefix('"')?));
            }
            _ => {}
        }
    }
    None
}

/// Parse Wine's `system.reg` text, keeping only the keys the GOG and Battle.net
/// readers use (see [`is_game_registry_key`]). Lenient: a key line is
/// `[path] timestamp` (`\\` is one `\`), a value line `"name"="text"` (or
/// `"name"=str(2):"text"` for an expandable string); `dword:`/`hex:` values, `@`
/// defaults, comments and anything unreadable are ignored, so a truncated file
/// yields the keys read before the cut.
pub(super) fn parse_system_reg(text: &str) -> Vec<RegKey> {
    let mut keys: Vec<RegKey> = Vec::new();
    // Whether the last key header was kept (its value lines are wanted).
    let mut open = false;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix('[') {
            open = false;
            if let Some((path, _)) = rest.rsplit_once(']') {
                let path = unescape_reg(path);
                if is_game_registry_key(&path) {
                    keys.push(RegKey {
                        path,
                        values: Vec::new(),
                    });
                    open = true;
                }
            }
            continue;
        }
        if !open {
            continue;
        }
        let Some(key) = keys.last_mut() else { continue };
        let Some((name, rest)) = split_quoted(line) else {
            continue;
        };
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = match rest.strip_prefix("str(") {
            Some(typed) => typed.split_once("):").map_or("", |(_, value)| value),
            None => rest,
        };
        if let Some((value, _)) = split_quoted(rest) {
            key.values.push((unescape_reg(name), unescape_reg(value)));
        }
    }
    keys
}

// -- Wine prefixes -------------------------------------------------------------------

/// Whether a folder looks like a Wine prefix.
fn is_prefix(dir: &Path) -> bool {
    dir.join("drive_c").is_dir() || dir.join("system.reg").is_file()
}

/// Subfolders of `dir`, sorted by name; empty when it cannot be read.
fn subfolders(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    out.sort();
    out
}

/// The `winePrefix` of every game in Heroic's `GamesConfig/*.json`
/// (`{ "<appName>": { "winePrefix": "/path" } }`).
pub(super) fn heroic_wine_prefixes(heroic: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(heroic.join("GamesConfig"))
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case("json"))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let Some(text) = read_capped(&file, MAX_CONFIG_BYTES) else {
            continue;
        };
        let Ok(Value::Object(games)) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        for game in games.values() {
            if let Some(prefix) = game.get("winePrefix").and_then(Value::as_str)
                && !prefix.trim().is_empty()
            {
                out.push(PathBuf::from(prefix.trim()));
            }
        }
    }
    out
}

/// The Wine prefixes to scan: `~/.wine`, the `extra` ones the launchers' configs
/// named, Heroic's `~/Games/Heroic/Prefixes` and Bottles' folders. Only real
/// prefixes (a `drive_c` or `system.reg`; a Proton prefix is its `pfx` folder),
/// de-duplicated by canonical path, at most [`MAX_PREFIXES`].
pub(super) fn prefix_candidates(home: &Path, extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut raw: Vec<PathBuf> = vec![home.join(".wine")];
    raw.extend(extra.iter().cloned());
    for folder in [
        home.join("Games/Heroic/Prefixes"),
        home.join("Games/Heroic/Prefixes/default"),
        home.join(".local/share/bottles/bottles"),
        home.join(".var/app/com.usebottles.bottles/data/bottles/bottles"),
    ] {
        raw.extend(subfolders(&folder));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for candidate in raw {
        for dir in [candidate.clone(), candidate.join("pfx")] {
            if out.len() >= MAX_PREFIXES {
                return out;
            }
            if !is_prefix(&dir) {
                continue;
            }
            let Ok(canonical) = fs::canonicalize(&dir) else {
                continue;
            };
            if seen.insert(canonical) {
                out.push(dir);
            }
        }
    }
    out
}

/// The games in one Wine prefix: Epic manifests under `drive_c`, and GOG and
/// Battle.net keys from `system.reg`. Each game is given both its Windows path
/// (`C:\...`, what a Wine process's command line shows) and its Linux path
/// under the prefix. A part that cannot be read contributes nothing.
pub(super) fn read_prefix(prefix: &Path) -> Vec<GameDir> {
    let mut roots = vec![path_key(&prefix.to_string_lossy())];
    if let Ok(canonical) = fs::canonicalize(prefix) {
        roots.push(path_key(&canonical.to_string_lossy()));
    }
    roots = roots
        .into_iter()
        .map(|r| r.trim_end_matches('/').to_string())
        .filter(|r| !r.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let manifests = prefix.join("drive_c/ProgramData/Epic/EpicGamesLauncher/Data/Manifests");
    let mut games: Vec<GameDir> = read_epic_raw(&manifests)
        .iter()
        .flat_map(|(name, raw)| game_dirs(name, GameSource::Epic, raw, &roots))
        .collect();
    if let Some(text) = read_capped(&prefix.join("system.reg"), MAX_REG_BYTES) {
        games.extend(registry_games(&parse_system_reg(&text), &roots));
    }
    games
}
