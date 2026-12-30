//! Which song is playing, for `Listening to <song>` (UI-235).
//!
//! Takes what the media players on this computer play
//! ([`owncord_platform::players`]) and picks one song, or none:
//!
//! - Web browsers and `OwnCord` itself never count: a video or a call in a tab
//!   is no listening, and the app's own sounds are no music. Neither does a
//!   player the user hid.
//! - A song without a title is none.
//! - With several players playing, the one picked last time stays while it
//!   plays on, else the first in the system's order, so that the answer does
//!   not flicker.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src-tauri/src/media_activity.rs`.

use owncord_platform::players::{PlayingSong, playing_songs};

/// The song that was picked.
#[derive(Clone, PartialEq, Eq)]
pub struct Song {
    /// What the system calls the player; the same on every run.
    pub player_id: String,
    /// The player's name, to show.
    pub player: String,
    /// The song's title, never blank.
    pub title: String,
    /// Who made it; may be empty.
    pub artist: String,
    /// How far into the song.
    pub position_ms: u64,
    /// How long it is; 0 when the player does not say.
    pub duration_ms: u64,
}

impl std::fmt::Debug for Song {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Song").finish_non_exhaustive()
    }
}

/// Every song that plays now in a player that may count. `None` when the
/// system did not say, which is not the same as silence. Runs on tokio.
pub async fn songs_playing() -> Option<Vec<PlayingSong>> {
    playing_songs(|id| is_browser(id) || is_own_app(id)).await
}

/// Picks the song, and remembers its player between two looks.
#[derive(Debug, Default)]
pub struct SongPicker {
    last: Option<String>,
}

impl SongPicker {
    /// The song among `songs`, without the players `hidden` says yes to.
    pub fn pick(&mut self, songs: Vec<PlayingSong>, hidden: impl Fn(&str) -> bool) -> Option<Song> {
        let mut left: Vec<PlayingSong> = songs
            .into_iter()
            .filter(|s| !s.title.trim().is_empty() && !s.player_id.trim().is_empty())
            .filter(|s| !hidden(&s.player_id))
            .collect();
        let kept = (self.last.as_deref())
            .and_then(|last| left.iter().position(|s| player_key(&s.player_id) == last));
        let picked = (!left.is_empty()).then(|| left.swap_remove(kept.unwrap_or(0)));
        self.last = picked.as_ref().map(|s| player_key(&s.player_id));
        picked.map(|s| Song {
            player: (s.player_name).unwrap_or_else(|| player_name(&s.player_id)),
            player_id: s.player_id,
            title: s.title.trim().to_owned(),
            artist: s.artist.trim().to_owned(),
            position_ms: s.position_ms,
            duration_ms: s.duration_ms,
        })
    }
}

/// An id's comparison key: ids match without regard to case.
#[must_use]
pub fn player_key(id: &str) -> String {
    id.trim().to_lowercase()
}

/// Names of web browsers: a word of the id that holds one is a browser.
const BROWSER_PARTS: &[&str] = &[
    "chrome",
    "chromium",
    "msedge",
    "microsoftedge",
    "firefox",
    "brave",
    "browser",
    "epiphany",
    "falkon",
    "konqueror",
    "iridium",
    "duckduckgo",
    "ungoogled",
    "midori",
    "seamonkey",
    "palemoon",
    "opera",
    "vivaldi",
    "librewolf",
    "waterfox",
    "floorp",
    "thorium",
    "yandex",
    "safari",
];
/// Short names that only count as a whole word ("arc", not "search").
const BROWSER_WORDS: &[&str] = &["edge", "zen", "arc"];

/// Whether a player id is a web browser's. Firefox and the browsers made from
/// it go by a hash of 16 digits on Windows; an id with "music" in it is never
/// one (Yandex Music is not Yandex Browser).
fn is_browser(id: &str) -> bool {
    let id = player_key(id);
    if id.contains("music") {
        return false;
    }
    if id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return true;
    }
    id.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| BROWSER_WORDS.contains(&word) || BROWSER_PARTS.iter().any(|p| word.contains(p)))
}

/// Whether a player id is `OwnCord`'s, this client's or the other one's.
fn is_own_app(id: &str) -> bool {
    player_key(id).contains("owncord")
}

/// Known players: a part of the id in lower case without anything but letters
/// and digits, and the name to show. The first match wins.
const KNOWN_PLAYERS: &[(&str, &str)] = &[
    ("spotify", "Spotify"),
    ("applemusic", "Apple Music"),
    ("itunes", "iTunes"),
    ("foobar2000", "foobar2000"),
    ("musicbee", "MusicBee"),
    ("aimp", "AIMP"),
    ("vlc", "VLC"),
    ("tidal", "TIDAL"),
    ("deezer", "Deezer"),
    ("amazonmusic", "Amazon Music"),
    ("youtubemusic", "YouTube Music"),
    ("ytmdesktop", "YouTube Music"),
    ("zunemusic", "Media Player"),
    ("wmplayer", "Windows Media Player"),
    ("winamp", "Winamp"),
    ("dopamine", "Dopamine"),
    ("mediamonkey", "MediaMonkey"),
];

/// The name for a player that does not tell its own: a known one's, else the
/// program's (`Foo.exe`), or the last part of a packaged app's family
/// (`Vendor.CoolPlayer_hash!App`).
fn player_name(id: &str) -> String {
    let id = id.trim();
    let squashed: String = (id.chars().filter(char::is_ascii_alphanumeric))
        .collect::<String>()
        .to_lowercase();
    if let Some((_, name)) = KNOWN_PLAYERS.iter().find(|(p, _)| squashed.contains(p)) {
        return (*name).to_owned();
    }
    let file = id.rsplit(['\\', '/']).next().unwrap_or(id);
    let name = match file.split_once('!') {
        Some((family, _)) => {
            let name = family.split('_').next().unwrap_or(family);
            name.rsplit('.').next().unwrap_or(name)
        }
        None => match file.rsplit_once('.') {
            Some((stem, end)) if end.eq_ignore_ascii_case("exe") => stem,
            _ => file,
        },
    };
    let name = name.trim();
    let mut letters = name.chars();
    match letters.next() {
        None => id.to_owned(),
        Some(first) if !name.chars().any(char::is_uppercase) => {
            first.to_uppercase().chain(letters).collect()
        }
        Some(_) => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plays(player_id: &str, title: &str) -> PlayingSong {
        PlayingSong {
            player_id: player_id.into(),
            player_name: None,
            title: title.into(),
            artist: " Band ".into(),
            position_ms: 1_000,
            duration_ms: 200_000,
        }
    }

    fn pick(picker: &mut SongPicker, ids: &[&str], hidden: &str) -> Option<String> {
        let songs = ids.iter().map(|id| plays(id, "Song")).collect();
        let song = picker.pick(songs, |id| player_key(id) == hidden);
        song.map(|s| s.player_id)
    }

    #[test]
    fn the_player_picked_last_stays_while_it_plays() {
        let mut picker = SongPicker::default();
        let mut now = |ids: &[&str], hidden| pick(&mut picker, ids, hidden);
        assert_eq!(now(&["a", "b"], "").as_deref(), Some("a"));
        assert_eq!(now(&["b", "A"], "").as_deref(), Some("A"));
        assert_eq!(now(&["b", "c"], "").as_deref(), Some("b"), "a stopped");
        assert_eq!(now(&["a", "b"], "b").as_deref(), Some("a"), "b is hidden");
        assert_eq!(now(&[], ""), None);
        assert_eq!(now(&["b", "a"], "").as_deref(), Some("b"), "a fresh start");
    }

    #[test]
    fn a_song_needs_a_title_and_is_trimmed() {
        let mut picker = SongPicker::default();
        assert_eq!(picker.pick(vec![plays("vlc", "  ")], |_| false), None);
        let mut song = plays("vlc", " Song ");
        let got = picker.pick(vec![song.clone()], |_| false).unwrap();
        assert_eq!((&*got.title, &*got.artist), ("Song", "Band"));
        assert_eq!(got.player, "VLC");
        song.player_name = Some("VLC media player".into());
        let got = picker.pick(vec![song], |_| false).unwrap();
        assert_eq!(got.player, "VLC media player");
    }

    #[test]
    fn browsers_are_known_by_their_ids() {
        for id in [
            "Chrome.exe",
            "MSEdge",
            "MicrosoftEdge_8wekyb3d8bbwe!MSEdge",
            "firefox",
            "BraveSoftware.Brave-Browser",
            "OperaGX.exe",
            "zen",
            "arc",
            "Yandex.exe",
            "plasma-browser-integration",
            "org.gnome.Epiphany",
            "org.qutebrowser.qutebrowser",
            "308046B0AF4A39CB",
        ] {
            assert!(is_browser(id), "{id}");
        }
        for id in [
            "Spotify.exe",
            "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic",
            "Yandex.Music",
            "vlc",
            "org.gnome.Lollypop",
            "search-tool",
            "charcoal",
            "308046B0AF4A39C",
            "308046B0AF4A39CG",
        ] {
            assert!(!is_browser(id), "{id}");
        }
    }

    #[test]
    fn the_apps_own_sounds_are_no_music() {
        assert!(is_own_app("OwnCord.exe") && is_own_app("com.owncord.native"));
        assert!(!is_own_app("spotify"));
    }

    #[test]
    fn a_player_without_a_name_gets_one_from_its_id() {
        for (id, name) in [
            ("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "Spotify"),
            ("AppleInc.AppleMusicWin_nzyj5cx40ttqa!App", "Apple Music"),
            ("th-ch.YouTube-Music", "YouTube Music"),
            ("wmplayer.exe", "Windows Media Player"),
            ("coolplayer.EXE", "Coolplayer"),
            (r"C:\Apps\Cool.exe", "Cool"),
            ("Vendor.CoolPlayer_abc123!App", "CoolPlayer"),
            ("!", "!"),
        ] {
            assert_eq!(player_name(id), name, "{id}");
        }
    }
}
