//! Which game is running, for "Playing <game>" (UI-128, UI-166).
//!
//! Takes the user's running programs ([`owncord_platform::programs`]) and
//! matches them against the games installed through Steam, Epic, Heroic (Epic
//! and GOG), GOG Galaxy, Battle.net and Lutris on this machine (Linux: also
//! those launchers' Wine prefixes) and against a small list of our own
//! (`games.json`). The answer is one game or `None`. The programs never leave
//! this device and are not logged.
//!
//! A Proton game shows up as its Windows command line
//! (`Z:\home\u\...\steamapps\common\Game\game.exe`), which normalises to
//! the same path as a native one.
//!
//! Matching, in priority order:
//! 0. A program whose path equals one the user added by hand, named as the
//!    user named it.
//! 1. A program whose path is inside an installed game's folder, unless its
//!    name is a launcher, crash reporter or other helper ([`is_helper`]).
//! 2. A program matching an entry of the own list: the path tails of the
//!    program (`cs2.exe`, `win64/cs2.exe`, ...), also with `64`, `x64` and
//!    `_64` removed, equal one of the entry's `exe` strings, and the entry's
//!    optional `args` is a substring of the command line.
//!
//! With several candidates the one that started first wins, so the answer does
//! not flicker. The libraries are read once and again only when a look finds a
//! program under a library's `steamapps/common/` folder it has not seen before
//! (a game installed while OwnCord runs). There is no file watching.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src-tauri/src/game_activity.rs` and
//! `game_activity/{libraries,launchers,wine}.rs`.

mod epic;
mod find;
mod launchers;
mod libraries;
#[cfg(any(target_os = "linux", test))]
mod lutris;
mod own_list;
mod picker;
mod process;
mod steam;
#[cfg(test)]
mod tests;
mod vdf;
#[cfg(any(target_os = "linux", test))]
mod wine;

use std::collections::HashSet;

use owncord_platform::programs::Program;

pub use picker::{ListedProgram, list_programs};
pub use process::path_key;

use find::{State, find_with};
use own_list::own_list;
use process::Proc;

/// Where a running game's name came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameSource {
    /// Steam.
    Steam,
    /// Epic, through its own launcher, Heroic or Legendary.
    Epic,
    /// GOG Galaxy or Heroic.
    Gog,
    /// Battle.net.
    Battlenet,
    /// Lutris.
    Lutris,
    /// Our own list.
    List,
    /// The user added it.
    Manual,
}

/// The running game.
#[derive(Clone, PartialEq, Eq)]
pub struct RunningGame {
    /// Its name, before any rename by the user.
    pub name: String,
    /// Where the name came from.
    pub source: GameSource,
    /// Unix milliseconds the game's program started.
    pub started_at_ms: u64,
}

impl std::fmt::Debug for RunningGame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunningGame")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// What the user decided about games, ready to match with.
#[derive(Default)]
pub struct Choices {
    /// Path key and name of the programs added by hand.
    manual: Vec<(String, String)>,
    /// [`game_key`]s of the names never shown.
    hidden: HashSet<String>,
}

impl Choices {
    /// The programs the user added, as path and name, and the names they hid.
    /// An entry without a path or a name is left out.
    #[must_use]
    pub fn new<'a>(
        manual: impl IntoIterator<Item = (&'a str, &'a str)>,
        hidden: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        Self {
            manual: manual
                .into_iter()
                .map(|(path, name)| (path_key(path), name.trim().to_owned()))
                .filter(|(path, name)| !path.is_empty() && !name.is_empty())
                .collect(),
            hidden: hidden.into_iter().map(game_key).collect(),
        }
    }

    fn is_hidden(&self, name: &str) -> bool {
        self.hidden.contains(&game_key(name))
    }

    /// The manual entry's name for a process, if one of its paths is the entry's.
    fn manual_name(&self, proc: &Proc) -> Option<&str> {
        self.manual
            .iter()
            .find(|(path, _)| proc.paths.contains(path))
            .map(|(_, name)| name.as_str())
    }
}

/// Finds the running game, and remembers the libraries between two looks.
/// Blocking (it reads the launchers' files): keep it off the UI thread.
#[derive(Default)]
pub struct GameFinder(Option<State>);

impl GameFinder {
    /// The game among `programs`, `None` when nothing recognised runs.
    pub fn find(&mut self, programs: &[Program], choices: &Choices) -> Option<RunningGame> {
        let procs: Vec<Proc> = programs.iter().map(Proc::new).collect();
        find_with(
            &procs,
            &mut self.0,
            libraries::load_installed,
            own_list(),
            choices,
            std::env::consts::OS,
        )
    }
}

/// A name's comparison key: names match without regard to case.
#[must_use]
pub fn game_key(name: &str) -> String {
    name.trim().to_lowercase()
}
