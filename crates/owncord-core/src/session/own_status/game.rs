//! The game this device shares, and the `activity_update` frames that keep the
//! server up to date with it (UI-166). The app says every now and then which
//! game runs. Two games the user gave the same name are still two games: the
//! first is cleared before the second, so the second gets its own time.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/lib/presence/gameActivity.ts`.

use std::fmt;

use owncord_proto::RequestId;
use owncord_proto::payloads::{ActivityUpdate, SharedGame};

use super::out::{Out, Told, cut};

/// Longest name the server takes, in characters.
pub const MAX_GAME_NAME_CHARS: usize = 128;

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
        cut(&self.name, MAX_GAME_NAME_CHARS)
    }
}

/// The game to share and what the server knows of it.
#[derive(Default)]
pub struct GameOut {
    wanted: Option<PlayedGame>,
    /// The shown name and [`PlayedGame::game`].
    pub(super) out: Out<(String, String)>,
}

impl GameOut {
    /// The game that runs now; `None` when none does or none is shared.
    pub fn want(&mut self, game: Option<PlayedGame>) {
        self.wanted = game.filter(|g| !g.shown().is_empty());
    }

    /// The next frame that brings the server up to date. Ask again after
    /// [`Self::sent`]: a change between two games with one name takes two.
    #[must_use]
    pub fn due(&self) -> Option<ActivityUpdate> {
        let told = self.out.told()?;
        let clear = ActivityUpdate { activity: None };
        let Some(game) = &self.wanted else {
            return (*told != Told::Nothing).then_some(clear);
        };
        let name = game.shown();
        match told {
            Told::Shown((shown, of)) if *shown == name => (*of != game.game).then_some(clear),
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
        let shown = frame.activity.as_ref().zip(self.wanted.as_ref());
        let shown = shown.map(|(shown, game)| (shown.name.clone(), game.game.clone()));
        self.out.sent(id, shown);
    }
}

#[cfg(test)]
mod tests {
    use owncord_proto::WsErrorCode;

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
        assert!(out.out.server_shows(true));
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
        out.out.signed_in();
        assert_eq!(flush(&mut out), ["Hades"]);
        assert!(out.out.server_shows(false));
        assert!(flush(&mut out).is_empty(), "the server cleared it itself");
        out.want(None);
        out.want(game("Hades", "Hades"));
        assert!(out.out.server_shows(true));
        assert!(!out.out.server_shows(true));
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
            assert!(!out.out.refused(new_request_id(), Some(code)), "not ours");
            assert!(out.out.refused(id, Some(code)));
            assert!(!out.out.refused(id, Some(code)), "once");
            assert_eq!(out.due().is_some(), again, "{code:?}");
            out.want(None);
            assert_eq!(flush(&mut out), ["-"], "even when nothing runs now");
        }
    }
}
