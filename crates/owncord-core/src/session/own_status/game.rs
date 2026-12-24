//! The game this device shares: what the server was last told on this
//! connection, and the `activity_update` frames that bring it up to date
//! (UI-166). The app says every now and then which game runs.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/lib/presence/gameActivity.ts`:
//!
//! - The game belongs to the connection, so each sign-in starts at nothing.
//! - Two games the user gave the same name are still two games: the first is
//!   cleared before the second, so the second gets its own time.
//! - A refusal is never shown. One that says "not now" is forgotten, and the
//!   next word of the app sends whatever runs then; after any other the frame
//!   goes out again only when the game changes.

use std::collections::VecDeque;
use std::fmt;

use owncord_proto::payloads::{ActivityUpdate, SharedGame};
use owncord_proto::{RequestId, WsErrorCode};

/// Longest name the server takes, in characters.
pub const MAX_GAME_NAME_CHARS: usize = 128;

/// Frames kept to know a refusal by.
const MAX_TRACKED: usize = 8;

/// The running game.
#[derive(Clone, PartialEq, Eq)]
pub struct PlayedGame {
    /// The name others see.
    pub name: String,
    /// Which game it is: the name it was found by, whatever the user calls it.
    pub game: String,
    /// When it started, Unix ms.
    pub started_at_ms: i64,
}

impl fmt::Debug for PlayedGame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayedGame")
            .field("name_len", &self.name.len())
            .finish_non_exhaustive()
    }
}

impl PlayedGame {
    /// The name as the server will show it: trimmed and cut at its limit.
    fn shown(&self) -> String {
        let cut: String = self.name.trim().chars().take(MAX_GAME_NAME_CHARS).collect();
        cut.trim_end().to_owned()
    }
}

/// What the server shows for this connection.
#[derive(Default, PartialEq, Eq)]
enum Told {
    #[default]
    Nothing,
    /// The shown name and [`PlayedGame::game`].
    Game(String, String),
    /// The last frame was refused for now.
    Unknown,
}

/// The game to share and what the server knows of it.
#[derive(Default)]
pub struct GameOut {
    wanted: Option<PlayedGame>,
    told: Told,
    /// The server shows games now.
    on: bool,
    sent: VecDeque<RequestId>,
}

impl GameOut {
    /// The game that runs now; `None` when none does or none is shared.
    pub fn want(&mut self, game: Option<PlayedGame>) {
        self.wanted = game.filter(|g| !g.shown().is_empty());
    }

    /// A new connection: the server knows of no game.
    pub fn signed_in(&mut self) {
        self.told = Told::Nothing;
        self.sent.clear();
    }

    /// Whether the server shows games. Turning it off clears them there, so
    /// nothing is sent for it. Returns whether that changed.
    pub fn server_shows(&mut self, on: bool) -> bool {
        if self.on == on {
            return false;
        }
        self.on = on;
        self.told = Told::Nothing;
        true
    }

    /// The next frame that brings the server up to date. Ask again after
    /// [`Self::sent`]: a change between two games with one name takes two.
    #[must_use]
    pub fn due(&self) -> Option<ActivityUpdate> {
        if !self.on {
            return None;
        }
        let clear = ActivityUpdate { activity: None };
        let Some(game) = &self.wanted else {
            return (self.told != Told::Nothing).then_some(clear);
        };
        let name = game.shown();
        match &self.told {
            Told::Game(told, of) if *told == name => (*of != game.game).then_some(clear),
            _ => Some(ActivityUpdate {
                activity: Some(SharedGame {
                    name,
                    started_at: game.started_at_ms,
                }),
            }),
        }
    }

    /// `frame` was written as `id`.
    pub fn sent(&mut self, id: RequestId, frame: &ActivityUpdate) {
        self.told = match (&frame.activity, &self.wanted) {
            (Some(shown), Some(game)) => Told::Game(shown.name.clone(), game.game.clone()),
            _ => Told::Nothing,
        };
        if self.sent.len() == MAX_TRACKED {
            self.sent.pop_front();
        }
        self.sent.push_back(id);
    }

    /// The server refused `id`. Returns whether it was one of ours.
    pub fn refused(&mut self, id: RequestId, code: Option<WsErrorCode>) -> bool {
        let Some(at) = self.sent.iter().position(|s| *s == id) else {
            return false;
        };
        self.sent.remove(at);
        if matches!(
            code,
            Some(
                WsErrorCode::RateLimited
                    | WsErrorCode::TimedOut
                    | WsErrorCode::NewMemberWait
                    | WsErrorCode::RequestTimeout
                    // The word that it is off was missed: a refusal can also
                    // come after a newer "on", so it does not count as one.
                    | WsErrorCode::GameActivityDisabled
            )
        ) {
            self.told = Told::Unknown;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::new_request_id;

    fn game(name: &str, game: &str) -> Option<PlayedGame> {
        Some(PlayedGame {
            name: name.into(),
            game: game.into(),
            started_at_ms: 7,
        })
    }

    /// Everything that goes out now: a name, or `-` for a clear.
    fn flush(out: &mut GameOut) -> Vec<String> {
        let mut all = Vec::new();
        while let Some(frame) = out.due() {
            assert!(all.len() < 3, "it settles");
            out.sent(new_request_id(), &frame);
            all.push(frame.activity.map_or("-".into(), |g| g.name));
        }
        all
    }

    fn on() -> GameOut {
        let mut out = GameOut::default();
        assert!(out.server_shows(true));
        out
    }

    #[test]
    fn only_a_change_goes_out_and_the_end_clears_it() {
        let mut out = on();
        assert!(flush(&mut out).is_empty(), "nothing to clear");
        out.want(game(" Hades ", "Hades"));
        assert_eq!(flush(&mut out), ["Hades"]);
        out.want(game("Hades", "Hades"));
        assert!(flush(&mut out).is_empty());
        out.want(game("Factorio", "Factorio"));
        assert_eq!(flush(&mut out), ["Factorio"]);
        out.want(None);
        assert_eq!(flush(&mut out), ["-"]);
        out.want(game("  ", "Hades"));
        assert!(flush(&mut out).is_empty(), "a blank name is no game");
        out.want(game(&"é".repeat(200), "Hades"));
        assert_eq!(flush(&mut out), ["é".repeat(128)]);
    }

    #[test]
    fn another_game_with_the_same_name_gets_its_own_time() {
        let mut out = on();
        out.want(game("Work", "Hades"));
        assert_eq!(flush(&mut out), ["Work"]);
        out.want(game("Work", "Factorio"));
        assert_eq!(flush(&mut out), ["-", "Work"]);
    }

    #[test]
    fn a_new_connection_and_the_servers_switch_start_at_nothing() {
        let mut out = on();
        out.want(game("Hades", "Hades"));
        flush(&mut out);
        out.signed_in();
        assert_eq!(flush(&mut out), ["Hades"]);
        assert!(out.server_shows(false));
        assert!(flush(&mut out).is_empty(), "the server cleared it itself");
        out.want(None);
        out.want(game("Hades", "Hades"));
        assert!(out.server_shows(true));
        assert!(!out.server_shows(true));
        assert_eq!(flush(&mut out), ["Hades"]);
    }

    #[test]
    fn not_now_is_asked_again_and_a_no_is_not() {
        for (code, again) in [
            (WsErrorCode::RateLimited, true),
            (WsErrorCode::GameActivityDisabled, true),
            (WsErrorCode::BadRequest, false),
        ] {
            let mut out = on();
            out.want(game("Hades", "Hades"));
            let frame = out.due().unwrap();
            let id = new_request_id();
            out.sent(id, &frame);
            assert!(!out.refused(new_request_id(), Some(code)), "not ours");
            assert!(out.refused(id, Some(code)));
            assert!(!out.refused(id, Some(code)), "once");
            assert_eq!(out.due().is_some(), again, "{code:?}");
            out.want(None);
            assert_eq!(flush(&mut out), ["-"], "even when nothing runs now");
        }
    }
}
