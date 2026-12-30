//! What the viewer themself shows the others: status, game, song and
//! typing.

mod chosen_status;
mod game;
mod out;
mod presence;
mod share;
mod shown;
mod song;
mod typing;

pub use game::{GameOut, MAX_GAME_NAME_CHARS, PlayedGame};
pub use presence::{PRESENCE_GAP, PRESENCE_RETRY, PresenceChange, PresenceOut, Waiting};
pub use song::{MAX_PLAYER_NAME_CHARS, MAX_SONG_CHARS, PlayedSong, SongOut};
pub use typing::{TYPING_SEND_INTERVAL, TypingOut};
