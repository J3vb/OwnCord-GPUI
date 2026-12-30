//! Sends what this device shares: the game and the song.

use owncord_proto::{RequestId, WsErrorCode};

use super::game::PlayedGame;
use super::song::PlayedSong;
use crate::session::{Live, Task, new_request_id, write};

impl Task {
    /// The game that runs now.
    pub(in crate::session) fn share_game(&mut self, game: Option<PlayedGame>, live: Option<&Live>) {
        self.game.want(game);
        if let Some(live) = live {
            self.flush_game(live);
        }
    }

    /// The song that plays now.
    pub(in crate::session) fn share_song(&mut self, song: Option<PlayedSong>, live: Option<&Live>) {
        self.song.want(song);
        if let Some(live) = live {
            self.flush_song(live);
        }
    }

    /// A new connection, which knows of nothing this device shares.
    pub(in crate::session) fn share_again(&mut self, live: &Live) {
        self.game.out.signed_in();
        self.song.out.signed_in();
        let policies = self.domain.server().policies();
        let (games, songs) = (policies.shows_games(), policies.shows_songs());
        self.game.out.server_shows(games);
        self.song.out.server_shows(songs);
        self.flush_game(live);
        self.flush_song(live);
    }

    /// The server may have said whether it shows games and songs.
    pub(in crate::session) fn follow_share_policy(&mut self, live: &Live) {
        let policies = self.domain.server().policies();
        let (games, songs) = (policies.shows_games(), policies.shows_songs());
        if self.game.out.server_shows(games) {
            self.flush_game(live);
        }
        if self.song.out.server_shows(songs) {
            self.flush_song(live);
        }
    }

    /// Whether the refused frame `id` was one of these.
    pub(in crate::session) fn share_refused(
        &mut self,
        id: RequestId,
        code: Option<WsErrorCode>,
    ) -> bool {
        self.game.out.refused(id, code) || self.song.out.refused(id, code)
    }

    /// Tells the server which game runs, when it does not know yet.
    fn flush_game(&mut self, live: &Live) {
        while let Some(frame) = self.game.due() {
            let id = new_request_id();
            if !write(live, Some(id), &frame) {
                return;
            }
            self.game.sent(id, &frame);
        }
    }

    /// Tells the server which song plays, when it does not know yet.
    fn flush_song(&mut self, live: &Live) {
        if let Some(frame) = self.song.due() {
            let id = new_request_id();
            if write(live, Some(id), &frame) {
                self.song.sent(id, &frame);
            }
        }
    }
}
