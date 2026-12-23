//! What the user decided about their games, `<config>/games.json` (UI-128).
//! It stays on this computer.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::document::{DocFile, Document, Migration};
use crate::error::{PersistError, file_name};

/// Longest name of a game, in characters (the server's limit).
pub const MAX_GAME_NAME_CHARS: usize = 128;
/// Longest program path, in characters.
pub const MAX_GAME_PATH_CHARS: usize = 4096;
/// Most games added by hand.
pub const MAX_ADDED_GAMES: usize = 100;
/// Most hidden games, and most renamed ones.
pub const MAX_GAME_CHOICES: usize = 500;
/// Most found games remembered.
pub const MAX_SEEN_GAMES: usize = 50;

/// A program the user added as a game.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedGame {
    /// Where the program is.
    pub path: String,
    /// The name the user gave it.
    pub name: String,
}

/// The choices.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GamesFile {
    /// The programs the user added.
    #[serde(default)]
    pub added: Vec<AddedGame>,
    /// The names of the games never shown to others.
    #[serde(default)]
    pub hidden: Vec<String>,
    /// The name others see, by the game's own name in lower case.
    #[serde(default)]
    pub renamed: BTreeMap<String, String>,
    /// The games found on this computer, newest first.
    #[serde(default)]
    pub seen: Vec<String>,
}

impl std::fmt::Debug for GamesFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GamesFile")
            .field("added", &self.added.len())
            .field("hidden", &self.hidden.len())
            .field("renamed", &self.renamed.len())
            .field("seen", &self.seen.len())
            .finish()
    }
}

impl Document for GamesFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &["added", "hidden", "renamed", "seen"];

    fn migrations() -> &'static [Migration] {
        &[]
    }
}

impl GamesFile {
    /// Whether every list and field is within the caps.
    #[must_use]
    pub fn within_bounds(&self) -> bool {
        let name = |n: &str| n.chars().count() <= MAX_GAME_NAME_CHARS;
        self.added.len() <= MAX_ADDED_GAMES
            && self.hidden.len() <= MAX_GAME_CHOICES
            && self.renamed.len() <= MAX_GAME_CHOICES
            && self.seen.len() <= MAX_SEEN_GAMES
            && self
                .added
                .iter()
                .all(|g| name(&g.name) && g.path.chars().count() <= MAX_GAME_PATH_CHARS)
            && self.hidden.iter().chain(&self.seen).all(|n| name(n))
            // Lower case can take more letters than the name itself.
            && self
                .renamed
                .iter()
                .all(|(k, v)| k.chars().count() <= 3 * MAX_GAME_NAME_CHARS && name(v))
    }

    /// Loads the file, treating an out-of-bounds file as corrupt.
    ///
    /// # Errors
    ///
    /// As [`DocFile::load`], plus [`PersistError::Corrupt`] when a cap is
    /// exceeded.
    pub fn load(path: &Path) -> Result<DocFile<Self>, PersistError> {
        let doc = DocFile::<Self>::load(path)?;
        if doc.value.within_bounds() {
            Ok(doc)
        } else {
            Err(PersistError::Corrupt {
                file: file_name(path),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_refuses_a_file_over_the_caps() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("games.json");
        let mut doc = GamesFile::load(&file).unwrap();
        assert_eq!(doc.value, GamesFile::default());
        doc.value = GamesFile {
            added: vec![AddedGame {
                path: r"C:\Games\Cool\cool.exe".into(),
                name: "Cool".into(),
            }],
            hidden: vec!["Hades".into()],
            renamed: [("factorio".into(), "Work".into())].into(),
            seen: vec!["Hades".into()],
        };
        doc.save().unwrap();
        let mut back = GamesFile::load(&file).unwrap();
        assert_eq!(back.value, doc.value);
        back.value.seen = vec!["x".repeat(MAX_GAME_NAME_CHARS + 1)];
        back.save().unwrap();
        let read = GamesFile::load(&file);
        assert!(matches!(read, Err(PersistError::Corrupt { .. })));
    }
}
