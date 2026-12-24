//! Epic: the manifests of the installed games.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/game_activity/libraries.rs`.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::launchers::read_capped;
use super::libraries::{GameDir, MAX_FILE_BYTES};
use super::{GameSource, path_key};

#[derive(Deserialize)]
struct EpicItem {
    #[serde(rename = "DisplayName")]
    display_name: Option<String>,
    #[serde(rename = "InstallLocation")]
    install_location: Option<String>,
    #[serde(rename = "AppCategories")]
    app_categories: Option<Vec<String>>,
    #[serde(rename = "bIsIncompleteInstall")]
    incomplete: Option<bool>,
}

/// `(name, raw InstallLocation)` from an Epic `*.item` manifest, with the
/// location as written (a Windows path). `None` for an unreadable file, a
/// half-finished install, an entry that is not a game (Epic tags games with
/// the `games` category) or one with no usable install folder.
pub(super) fn parse_epic_raw(json: &str) -> Option<(String, String)> {
    let item: EpicItem = serde_json::from_str(json).ok()?;
    if item.incomplete == Some(true) {
        return None;
    }
    if let Some(categories) = &item.app_categories
        && !categories.iter().any(|c| c.eq_ignore_ascii_case("games"))
    {
        return None;
    }
    let name = item.display_name?.trim().to_string();
    let raw = item.install_location?;
    if name.is_empty() || path_key(&raw).trim_end_matches('/').is_empty() {
        return None;
    }
    Some((name, raw))
}

/// A game from an Epic `*.item` manifest (see [`parse_epic_raw`]).
pub(super) fn parse_epic_item(json: &str) -> Option<GameDir> {
    let (name, raw) = parse_epic_raw(json)?;
    let location = path_key(&raw);
    Some(GameDir {
        name,
        source: GameSource::Epic,
        dir: format!("{}/", location.trim_end_matches('/')),
    })
}

/// `(name, raw InstallLocation)` of every game in an Epic manifests folder,
/// sorted; an unreadable folder or file contributes nothing.
#[cfg(any(target_os = "linux", test))]
pub(super) fn read_epic_raw(manifests: &Path) -> Vec<(String, String)> {
    let Ok(entries) = fs::read_dir(manifests) else {
        return Vec::new();
    };
    let mut games: Vec<(String, String)> = entries
        .filter_map(Result::ok)
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("item"))
        })
        .filter_map(|e| read_capped(&e.path(), MAX_FILE_BYTES))
        .filter_map(|text| parse_epic_raw(&text))
        .collect();
    games.sort();
    games
}

/// Every game in an Epic manifests folder.
pub(super) fn read_epic(manifests: &Path) -> Vec<GameDir> {
    let Ok(entries) = fs::read_dir(manifests) else {
        return Vec::new();
    };
    let mut games: Vec<GameDir> = entries
        .filter_map(Result::ok)
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("item"))
        })
        .filter_map(|e| read_capped(&e.path(), MAX_FILE_BYTES))
        .filter_map(|text| parse_epic_item(&text))
        .collect();
    games.sort_by(|a, b| a.name.cmp(&b.name));
    games
}

/// The Epic launcher's manifests folder. Windows only: on Linux, Epic games
/// come through Heroic, Legendary or a Wine prefix (`launchers.rs`, `wine.rs`).
pub(super) fn epic_manifest_dir() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let base = std::env::var_os("ProgramData")
        .map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from);
    Some(base.join(r"Epic\EpicGamesLauncher\Data\Manifests"))
}
