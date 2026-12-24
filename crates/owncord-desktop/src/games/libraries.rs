//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/game_activity/libraries.rs`.
//!
//! Installed-game libraries: what the launchers say is on this machine.
//!
//! Steam and Epic are read by `steam.rs` and `epic.rs`; Heroic, GOG Galaxy,
//! Battle.net, Lutris and Wine prefixes by `launchers.rs`, `lutris.rs` and
//! `wine.rs`. Each launcher keeps one small file per installed game with its
//! display name and install folder. The readers are pure functions over a
//! root path so tests run them over fixture files; only [`load_installed`]
//! (and the launcher loader it calls) knows where the launchers live on this
//! OS.

use super::GameSource;
use super::epic::{epic_manifest_dir, read_epic};
use super::steam::{read_steam_sandboxed, steam_roots, steam_sandboxes};

/// The largest file of Steam or Epic that is read. A real one has a few kB.
pub(super) const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// An installed game: its display name and its folder, normalised
/// (`path_key`) and ending in `/` so a prefix test is a folder test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GameDir {
    pub name: String,
    pub source: GameSource,
    pub(super) dir: String,
}

impl GameDir {
    /// A game whose already-normalised folder `dir` ends in `/`.
    pub(super) fn new(name: &str, source: GameSource, dir: String) -> Self {
        GameDir {
            name: name.to_string(),
            source,
            dir,
        }
    }

    #[cfg(test)]
    pub(super) fn dir(&self) -> &str {
        &self.dir
    }
}

/// Everything read from the launchers.
#[derive(Debug, Default)]
pub(super) struct Libraries {
    pub(super) games: Vec<GameDir>,
    /// Normalised `<library>/steamapps/common/` folders, each ending in `/`.
    pub(super) common_roots: Vec<String>,
}

impl Libraries {
    /// The installed game whose folder contains this normalised path.
    pub(super) fn game_dir_of(&self, path: &str) -> Option<&GameDir> {
        self.games.iter().find(|g| path.starts_with(&g.dir))
    }

    /// The `steamapps/common/<folder>/` this path is under when no manifest
    /// explains the folder (a game installed since the libraries were read, or
    /// a tool such as Proton). `None` for a path outside every library.
    pub(super) fn unknown_dir_of(&self, path: &str) -> Option<String> {
        let mut roots = self.common_roots.iter();
        let (root, below) = roots.find_map(|r| Some((r, path.strip_prefix(r.as_str())?)))?;
        let folder = below.split('/').next().filter(|f| !f.is_empty())?;
        Some(format!("{root}{folder}/"))
    }

    /// Add games read by another launcher reader, skipping any already known.
    pub(super) fn extend_games(&mut self, games: impl IntoIterator<Item = GameDir>) {
        for game in games {
            if !self.games.contains(&game) {
                self.games.push(game);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn push_game_for_test(&mut self, game: GameDir) {
        self.games.push(game);
    }

    #[cfg(test)]
    pub(super) fn games(&self) -> &[GameDir] {
        &self.games
    }
}

/// Read every library on this machine.
pub(super) fn load_installed() -> Libraries {
    let mut libs = read_steam_sandboxed(&steam_roots(), &steam_sandboxes());
    if let Some(dir) = epic_manifest_dir() {
        libs.extend_games(read_epic(&dir));
    }
    libs.extend_games(super::launchers::load_launcher_games());
    libs
}
