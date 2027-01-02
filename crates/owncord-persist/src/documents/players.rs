//! What the user decided about their media players, `<config>/players.json`
//! (UI-235). It stays on this computer.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::document::{DocFile, Document, Migration};
use crate::error::PersistError;

/// Longest id of a player, in characters.
pub const MAX_PLAYER_ID_CHARS: usize = 256;
/// Longest name of a player, in characters (the server's limit).
pub const MAX_PLAYER_NAME_CHARS: usize = 64;
/// Most hidden players.
pub const MAX_HIDDEN_PLAYERS: usize = 200;
/// Most players remembered.
pub const MAX_SEEN_PLAYERS: usize = 50;

/// A player that played on this computer.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenPlayer {
    /// What the system calls it.
    pub id: String,
    /// The name to show.
    pub name: String,
}

/// The choices.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayersFile {
    /// The ids of the players never shown to others.
    #[serde(default)]
    pub hidden: Vec<String>,
    /// The players seen on this computer, newest first.
    #[serde(default)]
    pub seen: Vec<SeenPlayer>,
}

impl std::fmt::Debug for PlayersFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlayersFile")
            .field("hidden", &self.hidden.len())
            .field("seen", &self.seen.len())
            .finish()
    }
}

impl Document for PlayersFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &["hidden", "seen"];

    fn migrations() -> &'static [Migration] {
        &[]
    }
}

impl PlayersFile {
    /// Whether every list and field is within the caps.
    #[must_use]
    pub fn within_bounds(&self) -> bool {
        let id = |id: &str| id.chars().count() <= MAX_PLAYER_ID_CHARS;
        let named = |p: &SeenPlayer| p.name.chars().count() <= MAX_PLAYER_NAME_CHARS;
        self.hidden.len() <= MAX_HIDDEN_PLAYERS
            && self.seen.len() <= MAX_SEEN_PLAYERS
            && self.hidden.iter().all(|hidden| id(hidden))
            && self.seen.iter().all(|p| id(&p.id) && named(p))
    }

    /// Loads the file, treating an out-of-bounds file as corrupt.
    ///
    /// # Errors
    ///
    /// As [`DocFile::load`], plus [`PersistError::Corrupt`] when a cap is
    /// exceeded.
    pub fn load(path: &Path) -> Result<DocFile<Self>, PersistError> {
        DocFile::load_within(path, Self::within_bounds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_over_the_caps_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("players.json");
        let mut doc = PlayersFile::load(&file).unwrap();
        doc.value.hidden = vec!["vlc".into()];
        doc.value.seen = vec![SeenPlayer {
            id: "vlc".into(),
            name: "VLC".into(),
        }];
        doc.save().unwrap();
        let mut back = PlayersFile::load(&file).unwrap();
        assert_eq!(back.value, doc.value);
        back.value.seen[0].name = "x".repeat(MAX_PLAYER_NAME_CHARS + 1);
        back.save().unwrap();
        let read = PlayersFile::load(&file);
        assert!(matches!(read, Err(PersistError::Corrupt { .. })));
    }
}
