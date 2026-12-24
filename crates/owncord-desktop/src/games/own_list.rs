//! Our own list of games (`games.json`) and how a program matches an entry.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/game_activity.rs`.

use std::collections::HashSet;
use std::sync::OnceLock;

use serde::Deserialize;

use super::path_key;

/// One entry of `games.json`, lower-cased at load.
#[derive(Debug, Deserialize)]
pub(super) struct ListEntry {
    pub(super) name: String,
    pub(super) exe: Vec<String>,
    pub(super) args: Option<String>,
    pub(super) os: Vec<String>,
}

pub(super) const GAMES_JSON: &str = include_str!("games.json");

/// Parse a games list. Entries are lower-cased here so matching compares like
/// with like; a malformed file yields no entries rather than a panic.
pub(super) fn parse_list(json: &str) -> Vec<ListEntry> {
    let mut entries: Vec<ListEntry> = serde_json::from_str(json).unwrap_or_default();
    for entry in &mut entries {
        for exe in &mut entry.exe {
            *exe = path_key(exe);
        }
        entry.args = entry.args.take().map(|a| a.to_lowercase());
    }
    entries
}

pub(super) fn own_list() -> &'static [ListEntry] {
    static LIST: OnceLock<Vec<ListEntry>> = OnceLock::new();
    LIST.get_or_init(|| {
        let list = parse_list(GAMES_JSON);
        if list.is_empty() {
            tracing::warn!("the bundled games list is empty or unreadable");
        }
        list
    })
}

/// Every path tail of a normalised path (`cs2.exe`, `win64/cs2.exe`, ...),
/// plus each tail with `x64`, `_64` and `64` removed, the way Discord's arRPC
/// matches (`wow-64.exe` finds `wow.exe`).
pub(super) fn path_tails(path: &str) -> HashSet<String> {
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let mut tails = HashSet::new();
    let mut rest = segments.as_slice();
    while let [_, shorter @ ..] = rest {
        let tail = rest.join("/");
        rest = shorter;
        for strip in ["x64", "_64", "64"] {
            if tail.contains(strip) {
                tails.insert(tail.replace(strip, ""));
            }
        }
        tails.insert(tail);
    }
    tails
}

pub(super) fn list_matches(
    entry: &ListEntry,
    tails: &HashSet<String>,
    cmdline: &str,
    os: &str,
) -> bool {
    entry.os.iter().any(|o| o == os)
        && entry.exe.iter().any(|exe| tails.contains(exe))
        && entry
            .args
            .as_ref()
            .is_none_or(|a| cmdline.contains(a.as_str()))
}
