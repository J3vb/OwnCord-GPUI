//! The user's games (UI-128): programs they added, games they hid or gave
//! another name, and the games found on this computer. It stays on this
//! computer; a server only gets the one name that shows.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/lib/prefs/gameActivityPrefs.ts`.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use owncord_desktop::games::{Choices, GameFinder, game_key, list_programs, path_key};
use owncord_persist::{
    AddedGame, GamesFile, MAX_ADDED_GAMES, MAX_GAME_CHOICES, MAX_GAME_NAME_CHARS,
    MAX_GAME_PATH_CHARS, MAX_SEEN_GAMES,
};
use owncord_platform::programs::running_programs;
use serde_json::Value;
use tokio::sync::watch;

pub use owncord_core::game::PlayedGame;
pub use owncord_desktop::games::{GameSource, ListedProgram, RunningGame};

/// Between two looks for the running game.
pub const GAME_POLL: Duration = Duration::from_secs(15);

/// Whether games can be found on this system.
pub const SEES_GAMES: bool = crate::streamer::SEES_PROGRAMS;

/// Receives every change as the whole document, to queue a disk write.
/// Called with the store's lock held; it must not block or call back into
/// the store.
pub trait GamesSink: Send + Sync + 'static {
    /// The choices changed.
    fn games_changed(&self, file: &GamesFile);
}

/// One row of "Your games".
#[derive(Clone, PartialEq, Eq)]
pub struct GameRow {
    /// The game's own name, or the name the user added it with.
    pub game: String,
    /// The name others see.
    pub shown: String,
    /// Set for a program the user added.
    pub path: Option<String>,
    /// Never shown to others.
    pub hidden: bool,
}

impl fmt::Debug for GameRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GameRow")
            .field("hidden", &self.hidden)
            .finish_non_exhaustive()
    }
}

/// The user's choices about their games.
#[derive(Default)]
pub struct GameStore {
    file: Mutex<GamesFile>,
    choices: watch::Sender<()>,
    sink: Option<Arc<dyn GamesSink>>,
    /// Which games are hidden is not known.
    unread: bool,
}

impl fmt::Debug for GameStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GameStore")
            .field("file", &*self.read())
            .field("saved", &self.sink.is_some())
            .finish()
    }
}

/// A name as kept: trimmed, 1 to 128 characters.
fn clean_name(name: &str) -> Option<String> {
    let name = name.trim();
    let fits = !name.is_empty() && name.chars().count() <= MAX_GAME_NAME_CHARS;
    (fits && !name.chars().any(char::is_control)).then(|| name.to_owned())
}

fn has(names: &[String], name: &str) -> bool {
    let key = game_key(name);
    names.iter().any(|n| game_key(n) == key)
}

fn without(names: &mut Vec<String>, name: &str) {
    let key = game_key(name);
    names.retain(|n| game_key(n) != key);
}

impl GameStore {
    /// The choices in `file`, saved through `sink`.
    #[must_use]
    pub fn new(file: GamesFile, sink: Option<Arc<dyn GamesSink>>) -> Self {
        Self {
            file: Mutex::new(file),
            choices: watch::Sender::new(()),
            sink,
            unread: false,
        }
    }

    /// The store of a file that could not be read. It shares no game, as it
    /// could be a hidden or a renamed one, and changes last for this run only.
    #[must_use]
    pub fn unread() -> Self {
        Self {
            unread: true,
            ..Self::default()
        }
    }

    fn read(&self) -> MutexGuard<'_, GamesFile> {
        self.file.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the file and saves it when that made a difference.
    fn change<R>(&self, tell: bool, f: impl FnOnce(&mut GamesFile) -> R) -> R {
        let mut file = self.read();
        let before = file.clone();
        let out = f(&mut file);
        if *file != before {
            if let Some(sink) = &self.sink {
                sink.games_changed(&file);
            }
            if tell {
                self.choices.send_replace(());
            }
        }
        out
    }

    /// Hears of every choice the user makes, not of the games found.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.choices.subscribe()
    }

    /// What to look for the running game with.
    #[must_use]
    pub fn for_look(&self) -> Choices {
        let file = self.read();
        Choices::new(
            file.added
                .iter()
                .map(|g| (g.path.as_str(), g.name.as_str())),
            file.hidden.iter().map(String::as_str),
        )
    }

    /// The name others see for `game`.
    #[must_use]
    pub fn shown(&self, game: &str) -> String {
        let file = self.read();
        let renamed = file.renamed.get(&game_key(game));
        renamed.map_or_else(|| game.to_owned(), Clone::clone)
    }

    /// The game to share for the one found: remembered for the list, under
    /// the name others see. `None` when the user hid it meanwhile, or when
    /// that is not known.
    #[must_use]
    pub fn to_share(&self, found: &RunningGame) -> Option<PlayedGame> {
        if self.unread || has(&self.read().hidden, &found.name) {
            return None;
        }
        if found.source != GameSource::Manual
            && let Some(name) = clean_name(&found.name)
        {
            self.change(false, |f| {
                if f.seen
                    .first()
                    .is_none_or(|n| game_key(n) != game_key(&name))
                {
                    without(&mut f.seen, &name);
                    f.seen.insert(0, name);
                    f.seen.truncate(MAX_SEEN_GAMES);
                }
            });
        }
        Some(PlayedGame {
            name: self.shown(&found.name),
            game: found.name.clone(),
            started_at_ms: i64::try_from(found.started_at_ms).unwrap_or(i64::MAX),
        })
    }

    /// The list: the programs added, the games found with the newest first,
    /// then hidden ones nothing else names, so they can be shown again.
    #[must_use]
    pub fn rows(&self) -> Vec<GameRow> {
        let file = self.read();
        let row = |game: &str, path: Option<&str>| GameRow {
            game: game.to_owned(),
            shown: (file.renamed.get(&game_key(game)))
                .map_or_else(|| game.to_owned(), Clone::clone),
            path: path.map(str::to_owned),
            hidden: has(&file.hidden, game),
        };
        let mut rows: Vec<GameRow> = file
            .added
            .iter()
            .map(|g| row(&g.name, Some(&g.path)))
            .collect();
        for name in file.seen.iter().chain(&file.hidden) {
            let key = game_key(name);
            if !rows.iter().any(|r| game_key(&r.game) == key) {
                rows.push(row(name, None));
            }
        }
        rows
    }

    /// Shows `game` to others, or never.
    pub fn set_hidden(&self, game: &str, hidden: bool) {
        self.change(true, |f| {
            without(&mut f.hidden, game);
            if hidden && f.hidden.len() < MAX_GAME_CHOICES {
                f.hidden.push(game.trim().to_owned());
            }
        });
    }

    /// Others see `game` as `shown`. A blank name, or the game's own, takes
    /// the rename away. `false`, with nothing changed, for a name that cannot
    /// be used.
    pub fn rename(&self, game: &str, shown: &str) -> bool {
        let new = clean_name(shown);
        if new.is_none() && !shown.trim().is_empty() {
            return false;
        }
        self.change(true, |f| {
            f.renamed.remove(&game_key(game));
            if let Some(new) = new.filter(|s| s != game.trim())
                && f.renamed.len() < MAX_GAME_CHOICES
            {
                f.renamed.insert(game_key(game), new);
            }
        });
        true
    }

    /// Whether the program at `path` is one the user added.
    #[must_use]
    pub fn is_added(&self, path: &str) -> bool {
        let key = path_key(path);
        self.read().added.iter().any(|g| path_key(&g.path) == key)
    }

    /// Whether no other program can be added.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.read().added.len() >= MAX_ADDED_GAMES
    }

    /// Adds the program at `path` as `name`, or renames the one added
    /// before. `false` for a name that cannot be used or a full list.
    pub fn add(&self, path: &str, name: &str) -> bool {
        let (path, key) = (path.trim(), path_key(path));
        let Some(name) = clean_name(name) else {
            return false;
        };
        if key.is_empty() || path.chars().count() > MAX_GAME_PATH_CHARS {
            return false;
        }
        self.change(true, |f| {
            let others = f.added.iter().filter(|g| path_key(&g.path) != key).count();
            if others >= MAX_ADDED_GAMES {
                return false;
            }
            f.added.retain(|g| path_key(&g.path) != key);
            f.added.push(AddedGame {
                path: path.to_owned(),
                name,
            });
            true
        })
    }

    /// Takes a program the user added away again, with what they chose for
    /// its name unless another game has that name too.
    pub fn remove(&self, path: &str) {
        let key = path_key(path);
        self.change(true, |f| {
            let Some(at) = f.added.iter().position(|g| path_key(&g.path) == key) else {
                return;
            };
            let name = f.added.remove(at).name;
            let named = game_key(&name);
            if !has(&f.seen, &name) && !f.added.iter().any(|g| game_key(&g.name) == named) {
                f.renamed.remove(&named);
                without(&mut f.hidden, &name);
            }
        });
    }

    /// Takes over the choices of the current client where the user made none
    /// here. Returns how many.
    pub fn import(&self, from: &GamesFile) -> usize {
        self.change(true, |f| {
            let mut taken = 0;
            for game in &from.added {
                let key = path_key(&game.path);
                if f.added.len() < MAX_ADDED_GAMES
                    && !f.added.iter().any(|g| path_key(&g.path) == key)
                {
                    f.added.push(game.clone());
                    taken += 1;
                }
            }
            for name in &from.hidden {
                if f.hidden.len() < MAX_GAME_CHOICES && !has(&f.hidden, name) {
                    f.hidden.push(name.clone());
                    taken += 1;
                }
            }
            for (game, shown) in &from.renamed {
                if f.renamed.len() < MAX_GAME_CHOICES && !f.renamed.contains_key(game) {
                    f.renamed.insert(game.clone(), shown.clone());
                    taken += 1;
                }
            }
            for name in &from.seen {
                if f.seen.len() < MAX_SEEN_GAMES && !has(&f.seen, name) {
                    f.seen.push(name.clone());
                }
            }
            taken
        })
    }
}

/// The current client's `gameActivityGames` and `gameActivitySeen`
/// preferences; what cannot be used is left out.
#[must_use]
pub(crate) fn from_current_client(prefs: &BTreeMap<String, Value>) -> GamesFile {
    let store = GameStore::default();
    let games = prefs.get("gameActivityGames");
    let part = |name: &str| games.and_then(|g| g.get(name));
    let list = |v: Option<&Value>| v.and_then(Value::as_array).cloned().unwrap_or_default();
    for game in list(part("manual")) {
        let text = |k: &str| game.get(k).and_then(Value::as_str);
        if let (Some(path), Some(name)) = (text("path"), text("name"))
            && !store.is_added(path)
        {
            store.add(path, name);
        }
    }
    let names = |v: Option<&Value>| -> Vec<String> {
        list(v)
            .iter()
            .filter_map(|n| clean_name(n.as_str()?))
            .collect()
    };
    for name in names(part("hidden")) {
        store.set_hidden(&name, true);
    }
    for (game, shown) in part("renames")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        if let (Some(game), Some(shown)) = (clean_name(game), shown.as_str()) {
            store.rename(&game, shown);
        }
    }
    let mut file = store.read().clone();
    for name in names(prefs.get("gameActivitySeen")) {
        if file.seen.len() < MAX_SEEN_GAMES && !has(&file.seen, &name) {
            file.seen.push(name);
        }
    }
    file
}

/// Looks for the running game; keeps what the launchers said between looks.
#[derive(Clone, Default)]
pub struct GameLook(Arc<Mutex<GameFinder>>);

impl GameLook {
    /// The game that runs now. Blocking: call it off the UI thread.
    #[must_use]
    pub fn find(&self, choices: &Choices) -> Option<RunningGame> {
        let programs = running_programs()?;
        let mut finder = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        finder.find(&programs, choices)
    }
}

/// The programs that run now, to pick a game from. Blocking: call it off the
/// UI thread.
#[must_use]
pub fn programs_to_pick() -> Vec<ListedProgram> {
    running_programs().map_or_else(Vec::new, |all| list_programs(&all))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, source: GameSource) -> RunningGame {
        RunningGame {
            name: name.into(),
            source,
            started_at_ms: 7,
        }
    }

    fn names(store: &GameStore) -> Vec<(String, String, bool)> {
        let row = |r: GameRow| (r.game, r.shown, r.hidden);
        store.rows().into_iter().map(row).collect()
    }

    #[test]
    fn a_found_game_is_remembered_and_shared_under_its_new_name() {
        let store = GameStore::default();
        let heard = store.subscribe();
        store.to_share(&found("Hades", GameSource::Steam)).unwrap();
        store.to_share(&found("Factorio", GameSource::Gog)).unwrap();
        assert!(!heard.has_changed().unwrap(), "no choice of the user");
        store.rename("HADES", " Homework ");
        assert!(heard.has_changed().unwrap());
        let game = store.to_share(&found("Hades", GameSource::Steam)).unwrap();
        assert_eq!(
            (game.name.as_str(), game.game.as_str()),
            ("Homework", "Hades")
        );
        assert_eq!(
            names(&store),
            [
                ("Hades".into(), "Homework".into(), false),
                ("Factorio".into(), "Factorio".into(), false)
            ]
        );
        // One that cannot be used leaves the name as it was.
        assert!(!store.rename("Hades", &"x".repeat(MAX_GAME_NAME_CHARS + 1)));
        assert!(!store.rename("Hades", "a\u{7}b"));
        assert_eq!(store.shown("Hades"), "Homework");
        assert!(store.rename("Hades", "  "));
        assert_eq!(store.shown("Hades"), "Hades");
        store.set_hidden("hades", true);
        assert_eq!(store.to_share(&found("Hades", GameSource::Steam)), None);
        store.set_hidden("Hades", false);
        assert!(store.to_share(&found("Hades", GameSource::Steam)).is_some());
    }

    #[test]
    fn an_added_program_is_there_once_and_goes_with_its_choices() {
        let store = GameStore::default();
        assert!(store.add(r"C:\Games\Cool\cool.exe", "Cool"));
        assert!(store.add(r"c:\games\cool\COOL.exe", "Cooler"));
        assert!(store.is_added(r"C:/Games/Cool/cool.exe"));
        assert!(!store.add("/opt/x", " "), "no name");
        assert!(!store.add("/opt/x", &"x".repeat(129)));
        store
            .to_share(&found("Cooler", GameSource::Manual))
            .unwrap();
        assert_eq!(names(&store).len(), 1);
        store.set_hidden("Cooler", true);
        store.rename("Cooler", "Work");
        store.remove(r"C:\Games\Cool\cool.exe");
        assert!(store.rows().is_empty());
        // The same name found by itself keeps what was chosen for it.
        store.to_share(&found("Cooler", GameSource::Steam)).unwrap();
        store.add("/opt/cooler", "Cooler");
        store.set_hidden("Cooler", true);
        store.remove("/opt/cooler");
        assert_eq!(names(&store), [("Cooler".into(), "Cooler".into(), true)]);
    }

    #[test]
    fn the_current_clients_choices_come_over_beside_the_ones_made_here() {
        let prefs = serde_json::json!({
            "gameActivityGames": {
                "manual": [
                    {"path": "/opt/cool", "name": "Cool"},
                    {"path": "/OPT/cool", "name": "Twice"},
                    {"path": 4, "name": "Odd"}, {"name": "No path"}, "x"
                ],
                "hidden": ["Hades", "hades", "", 3],
                "renames": {"Factorio": "Work", "Hades": 1}
            },
            "gameActivitySeen": ["Factorio", "Hades", "FACTORIO"]
        });
        let from = from_current_client(&serde_json::from_value(prefs).unwrap());
        let store = GameStore::default();
        store.rename("Factorio", "Mine");
        assert_eq!(store.import(&from), 2, "Cool and hidden Hades");
        assert_eq!(
            names(&store),
            [
                ("Cool".into(), "Cool".into(), false),
                ("Factorio".into(), "Mine".into(), false),
                ("Hades".into(), "Hades".into(), true)
            ]
        );
        assert_eq!(store.import(&from), 0);
        assert_eq!(from_current_client(&BTreeMap::new()), GamesFile::default());
    }
}
