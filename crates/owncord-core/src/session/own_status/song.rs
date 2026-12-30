//! The song this device shares, and the `listening_update` frames that keep the
//! server up to date with it (UI-235). The app says every now and then which
//! song plays; the same title, artist and player are the same song, wherever
//! the player is in it.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/lib/presence/musicActivity.ts`.

use std::fmt;

use owncord_proto::RequestId;
use owncord_proto::payloads::{ListeningUpdate, SharedSong};

use super::out::{Out, Told, cut};

/// Longest title and longest artist the server takes, in characters.
pub const MAX_SONG_CHARS: usize = 128;
/// Longest player name the server takes, in characters.
pub const MAX_PLAYER_NAME_CHARS: usize = 64;

/// The song that plays.
#[derive(Clone, PartialEq, Eq)]
pub struct PlayedSong {
    /// Its title.
    pub title: String,
    /// Who made it; may be empty.
    pub artist: String,
    /// The name of the player.
    pub player: String,
    /// When it would have started without a pause or a jump, Unix ms.
    pub started_at_ms: i64,
    /// How long it is, 0 when that is not known.
    pub duration_ms: u64,
}

impl fmt::Debug for PlayedSong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayedSong")
            .field("title_len", &self.title.len())
            .finish_non_exhaustive()
    }
}

impl PlayedSong {
    /// The song as the server will show it; `None` without a title or a player,
    /// which the server does not take.
    fn shown(self) -> Option<SharedSong> {
        let shown = SharedSong {
            title: cut(&self.title, MAX_SONG_CHARS),
            artist: cut(&self.artist, MAX_SONG_CHARS),
            player: cut(&self.player, MAX_PLAYER_NAME_CHARS),
            started_at: self.started_at_ms,
            duration_ms: i64::try_from(self.duration_ms).unwrap_or(i64::MAX),
        };
        (!shown.title.is_empty() && !shown.player.is_empty()).then_some(shown)
    }
}

/// Title, artist and player.
type SongKey = (String, String, String);

fn key(song: &SharedSong) -> SongKey {
    let SharedSong {
        title,
        artist,
        player,
        ..
    } = song.clone();
    (title, artist, player)
}

/// The song to share and what the server knows of it.
#[derive(Default)]
pub struct SongOut {
    wanted: Option<SharedSong>,
    pub(super) out: Out<SongKey>,
}

impl SongOut {
    /// The song that plays now; `None` when none does or none is shared.
    pub fn want(&mut self, song: Option<PlayedSong>) {
        self.wanted = song.and_then(PlayedSong::shown);
    }

    /// The frame that brings the server up to date.
    #[must_use]
    pub fn due(&self) -> Option<ListeningUpdate> {
        let news = match (self.out.told()?, &self.wanted) {
            (Told::Nothing, None) => false,
            (Told::Shown(told), Some(song)) => *told != key(song),
            _ => true,
        };
        news.then(|| ListeningUpdate {
            listening: self.wanted.clone(),
        })
    }

    /// `frame` was written as `id`.
    pub fn sent(&mut self, id: RequestId, frame: &ListeningUpdate) {
        self.out.sent(id, frame.listening.as_ref().map(key));
    }
}

#[cfg(test)]
mod tests {
    use owncord_proto::WsErrorCode;

    use super::*;
    use crate::session::new_request_id;

    fn song(title: &str, started_at_ms: i64) -> PlayedSong {
        PlayedSong {
            title: title.into(),
            artist: "Band".into(),
            player: "Spotify".into(),
            started_at_ms,
            duration_ms: 200_000,
        }
    }

    /// What goes out now: the frame's song, `Some(None)` for a clear.
    fn flush(out: &mut SongOut) -> Option<Option<SharedSong>> {
        let frame = out.due()?;
        out.sent(new_request_id(), &frame);
        assert_eq!(out.due(), None, "one frame is enough");
        Some(frame.listening)
    }

    fn title(sent: Option<Option<SharedSong>>) -> Option<Option<String>> {
        sent.map(|song| song.map(|s| s.title))
    }

    fn on() -> SongOut {
        let mut out = SongOut::default();
        assert!(out.out.server_shows(true));
        out
    }

    #[test]
    fn only_another_song_goes_out_and_the_end_clears_it() {
        let mut out = on();
        assert_eq!(flush(&mut out), None, "nothing to clear");
        out.want(Some(song("One", 7)));
        let sent = flush(&mut out).unwrap().unwrap();
        assert_eq!((sent.started_at, sent.duration_ms), (7, 200_000));
        out.want(Some(song("One", 9_000)));
        assert_eq!(flush(&mut out), None, "a jump in the song is no news");
        out.want(Some(PlayedSong {
            player: "VLC".into(),
            ..song("One", 7)
        }));
        assert!(flush(&mut out).is_some(), "the player is");
        out.want(None);
        assert_eq!(flush(&mut out), Some(None));
        assert_eq!(flush(&mut out), None);
    }

    #[test]
    fn a_text_is_cut_and_a_song_needs_a_title_and_a_player() {
        let mut out = on();
        out.want(Some(PlayedSong {
            title: format!("  {}", "é".repeat(200)),
            artist: String::new(),
            player: "p".repeat(100),
            ..song("", 7)
        }));
        let sent = flush(&mut out).unwrap().unwrap();
        assert_eq!(sent.title, "é".repeat(MAX_SONG_CHARS));
        assert_eq!(sent.artist, "");
        assert_eq!(sent.player, "p".repeat(MAX_PLAYER_NAME_CHARS));
        out.want(Some(song("  ", 7)));
        assert_eq!(flush(&mut out), Some(None));
        out.want(Some(PlayedSong {
            player: " ".into(),
            ..song("One", 7)
        }));
        assert_eq!(flush(&mut out), None);
    }

    #[test]
    fn a_new_connection_and_the_servers_switch_send_it_once_again() {
        let mut out = on();
        out.want(Some(song("One", 7)));
        flush(&mut out);
        out.out.signed_in();
        assert_eq!(title(flush(&mut out)), Some(Some("One".into())));
        assert!(out.out.server_shows(false));
        assert_eq!(flush(&mut out), None, "the server cleared it itself");
        assert!(out.out.server_shows(true));
        assert_eq!(title(flush(&mut out)), Some(Some("One".into())));
        assert!(!out.out.server_shows(true));
        assert_eq!(flush(&mut out), None);
    }

    /// After "not now" the next word sends what plays then, even nothing.
    #[test]
    fn a_song_refused_for_now_is_not_queued() {
        let mut out = on();
        out.want(Some(song("One", 7)));
        let frame = out.due().unwrap();
        let id = new_request_id();
        out.sent(id, &frame);
        out.want(Some(song("Two", 7)));
        assert!(out.out.refused(id, Some(WsErrorCode::RateLimited)));
        assert_eq!(title(flush(&mut out)), Some(Some("Two".into())));
        let mut out = on();
        out.want(Some(song("One", 7)));
        out.sent(id, &frame);
        out.want(None);
        assert!(out.out.refused(id, Some(WsErrorCode::RateLimited)));
        assert_eq!(flush(&mut out), Some(None));
    }
}
