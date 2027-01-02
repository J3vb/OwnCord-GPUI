//! The media players of this computer (UI-235): the ones seen playing, and the
//! ones the user never shows to others. It stays on this computer; a server
//! only gets the one song that plays.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/lib/prefs/musicActivityPrefs.ts`.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use owncord_desktop::music::{SongPicker, player_key, songs_playing};
use owncord_persist::{
    MAX_HIDDEN_PLAYERS, MAX_PLAYER_ID_CHARS, MAX_PLAYER_NAME_CHARS, MAX_SEEN_PLAYERS, PlayersFile,
    SeenPlayer,
};
use serde_json::Value;
use tokio::sync::watch;

use crate::saved_choices::{ChoicesSink, SavedChoices, to_front};

pub use owncord_core::song::PlayedSong;
pub use owncord_desktop::music::Song;

/// Whether songs can be read on this system.
pub const SEES_SONGS: bool = cfg!(any(windows, target_os = "linux"));

/// One row of "Your players".
#[derive(Clone, PartialEq, Eq)]
pub struct PlayerRow {
    /// What the system calls it.
    pub id: String,
    /// Its name; the id for one that was never seen here.
    pub name: String,
    /// Never shown to others.
    pub hidden: bool,
}

impl fmt::Debug for PlayerRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayerRow")
            .field("hidden", &self.hidden)
            .finish_non_exhaustive()
    }
}

/// The user's choices about their players.
#[derive(Debug, Default)]
pub struct PlayerStore {
    choices: SavedChoices<PlayersFile>,
    /// Which players are hidden is not known.
    unread: bool,
}

/// A text as kept: trimmed, 1 to `max` characters.
fn clean(text: &str, max: usize) -> Option<String> {
    let text = text.trim();
    (!text.is_empty() && text.chars().count() <= max).then(|| text.to_owned())
}

fn has(ids: &[String], id: &str) -> bool {
    let key = player_key(id);
    ids.iter().any(|held| player_key(held) == key)
}

impl PlayerStore {
    /// The choices in `file`, saved through `sink`.
    #[must_use]
    pub fn new(file: PlayersFile, sink: Option<Arc<dyn ChoicesSink<PlayersFile>>>) -> Self {
        Self {
            choices: SavedChoices::new(file, sink),
            unread: false,
        }
    }

    /// The store of a file that could not be read. It shares no song, as it
    /// could be a hidden player's, and changes last for this run only.
    #[must_use]
    pub fn unread() -> Self {
        Self {
            unread: true,
            ..Self::default()
        }
    }

    /// Hears of every choice the user makes, not of the players seen.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.choices.subscribe()
    }

    /// Whether the player `id` is not to be shown: the user hid it, or it is
    /// not known whether they did.
    #[must_use]
    pub fn is_hidden(&self, id: &str) -> bool {
        self.unread || has(&self.choices.read().hidden, id)
    }

    /// The song to share for the one that plays now; its player is remembered
    /// for the list. `None` when the player is hidden meanwhile.
    #[must_use]
    pub fn to_share(&self, song: &Song) -> Option<PlayedSong> {
        if self.is_hidden(&song.player_id) {
            return None;
        }
        self.remember(song);
        let position = i64::try_from(song.position_ms).unwrap_or(i64::MAX);
        Some(PlayedSong {
            title: song.title.clone(),
            artist: song.artist.clone(),
            player: song.player.clone(),
            started_at_ms: jiff::Timestamp::now()
                .as_millisecond()
                .saturating_sub(position),
            duration_ms: song.duration_ms,
        })
    }

    fn remember(&self, song: &Song) {
        let name: String = (song.player.trim().chars())
            .take(MAX_PLAYER_NAME_CHARS)
            .collect();
        if let (Some(id), Some(name)) = (
            clean(&song.player_id, MAX_PLAYER_ID_CHARS),
            clean(&name, MAX_PLAYER_NAME_CHARS),
        ) {
            let key = player_key(&id);
            let seen = SeenPlayer { id, name };
            self.choices.change(false, |f| {
                to_front(&mut f.seen, seen, MAX_SEEN_PLAYERS, |p| {
                    player_key(&p.id) == key
                });
            });
        }
    }

    /// The list: the players seen with the newest first, then hidden ones
    /// nothing else names, so they can be shown again.
    #[must_use]
    pub fn rows(&self) -> Vec<PlayerRow> {
        let file = self.choices.read();
        let mut rows: Vec<PlayerRow> = (file.seen.iter())
            .map(|p| PlayerRow {
                id: p.id.clone(),
                name: p.name.clone(),
                hidden: has(&file.hidden, &p.id),
            })
            .collect();
        for id in &file.hidden {
            if !rows.iter().any(|r| player_key(&r.id) == player_key(id)) {
                rows.push(PlayerRow {
                    id: id.clone(),
                    name: id.clone(),
                    hidden: true,
                });
            }
        }
        rows
    }

    /// Shows the player `id` to others, or never.
    pub fn set_hidden(&self, id: &str, hidden: bool) {
        let key = player_key(id);
        self.choices.change(true, |f| {
            f.hidden.retain(|held| player_key(held) != key);
            if hidden && f.hidden.len() < MAX_HIDDEN_PLAYERS {
                f.hidden.push(id.trim().to_owned());
            }
        });
    }

    /// Takes over the choices of the current client where the user made none
    /// here. Returns how many.
    pub fn import(&self, from: &PlayersFile) -> usize {
        let taken = self.choices.change(true, |f| {
            let before = f.hidden.len();
            for id in &from.hidden {
                add_hidden(&mut f.hidden, id);
            }
            add_seen(&mut f.seen, from.seen.iter().cloned());
            f.hidden.len() - before
        });
        taken.unwrap_or_default()
    }
}

fn add_hidden(hidden: &mut Vec<String>, id: &str) {
    if hidden.len() < MAX_HIDDEN_PLAYERS && !has(hidden, id) {
        hidden.push(id.to_owned());
    }
}

/// Adds the players that are not there yet, behind the others.
fn add_seen(seen: &mut Vec<SeenPlayer>, from: impl IntoIterator<Item = SeenPlayer>) {
    for player in from {
        let key = player_key(&player.id);
        if seen.len() < MAX_SEEN_PLAYERS && !seen.iter().any(|p| player_key(&p.id) == key) {
            seen.push(player);
        }
    }
}

/// The current client's `musicActivityPlayers` and `musicActivitySeen`
/// preferences; what cannot be used is left out.
#[must_use]
pub(crate) fn from_current_client(prefs: &BTreeMap<String, Value>) -> PlayersFile {
    let list = |v: Option<&Value>| v.and_then(Value::as_array).cloned().unwrap_or_default();
    let players = prefs.get("musicActivityPlayers");
    let mut file = PlayersFile::default();
    for id in list(players.and_then(|p| p.get("hidden"))) {
        if let Some(id) = id.as_str().and_then(|id| clean(id, MAX_PLAYER_ID_CHARS)) {
            add_hidden(&mut file.hidden, &id);
        }
    }
    let seen = list(prefs.get("musicActivitySeen"));
    let seen = seen.iter().filter_map(|player| {
        let text = |key: &str, max| clean(player.get(key)?.as_str()?, max);
        Some(SeenPlayer {
            id: text("id", MAX_PLAYER_ID_CHARS)?,
            name: text("name", MAX_PLAYER_NAME_CHARS)?,
        })
    });
    add_seen(&mut file.seen, seen);
    file
}

/// Looks for the song that plays; remembers its player between looks.
#[derive(Clone, Default)]
pub struct SongLook(Arc<Mutex<SongPicker>>);

impl SongLook {
    /// The song that plays, without the players hidden in `players`; `None`
    /// when the system did not say, which is not silence. Runs on tokio.
    pub async fn look(&self, players: &PlayerStore) -> Option<Option<Song>> {
        let songs = songs_playing().await?;
        let mut picker = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Some(picker.pick(songs, |id| players.is_hidden(id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, player: &str) -> Song {
        Song {
            player_id: id.into(),
            player: player.into(),
            title: "Song".into(),
            artist: "Band".into(),
            position_ms: 60_000,
            duration_ms: 200_000,
        }
    }

    fn names(store: &PlayerStore) -> Vec<(String, bool)> {
        let row = |r: PlayerRow| (r.name, r.hidden);
        store.rows().into_iter().map(row).collect()
    }

    #[test]
    fn a_player_that_was_seen_is_listed_and_can_be_hidden() {
        let store = PlayerStore::default();
        let heard = store.subscribe();
        let shared = store.to_share(&song("Spotify.exe", "Spotify")).unwrap();
        let ago = jiff::Timestamp::now().as_millisecond() - shared.started_at_ms;
        assert!((60_000..70_000).contains(&ago), "{ago}");
        store.to_share(&song("vlc.exe", &"x".repeat(80))).unwrap();
        assert!(!heard.has_changed().unwrap(), "no choice of the user");
        assert_eq!(
            names(&store),
            [("x".repeat(64), false), ("Spotify".into(), false)]
        );
        store.set_hidden(" SPOTIFY.exe", true);
        assert!(heard.has_changed().unwrap());
        assert_eq!(store.to_share(&song("Spotify.exe", "Spotify")), None);
        assert_eq!(names(&store)[1], ("Spotify".into(), true));
        store.set_hidden("spotify.exe", false);
        assert!(store.to_share(&song("Spotify.exe", "Spotify")).is_some());
        assert_eq!(names(&store)[0].0, "Spotify", "the newest first");
    }

    /// Which players are hidden is not known then.
    #[test]
    fn a_file_that_was_not_read_shares_nothing() {
        let store = PlayerStore::unread();
        assert_eq!(store.to_share(&song("vlc", "VLC")), None);
        assert!(store.rows().is_empty());
    }

    #[test]
    fn the_current_clients_choices_come_over_beside_the_ones_made_here() {
        let prefs = serde_json::json!({
            "musicActivityPlayers": {"hidden": ["foo.exe", "FOO.exe", " ", 3, "x".repeat(257)]},
            "musicActivitySeen": [
                {"id": "vlc.exe", "name": "VLC"}, {"id": "VLC.exe", "name": "Twice"},
                {"id": "a"}, {"id": "b", "name": "n".repeat(65)}, "c"
            ]
        });
        let from = from_current_client(&serde_json::from_value(prefs).unwrap());
        let store = PlayerStore::default();
        store.to_share(&song("Spotify.exe", "Spotify")).unwrap();
        store.set_hidden("Spotify.exe", true);
        assert_eq!(store.import(&from), 1);
        assert_eq!(
            names(&store),
            [
                ("Spotify".into(), true),
                ("VLC".into(), false),
                ("foo.exe".into(), true)
            ]
        );
        assert_eq!(store.import(&from), 0);
        let none = from_current_client(&BTreeMap::new());
        assert_eq!(none, PlayersFile::default());
    }
}
