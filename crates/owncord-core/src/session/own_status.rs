//! What the viewer themself shows the others: status, game and typing.

mod chosen_status;
mod game;
mod presence;
mod shown;
mod typing;

pub use game::{GameOut, MAX_GAME_NAME_CHARS, PlayedGame};
pub use presence::{PRESENCE_GAP, PRESENCE_RETRY, PresenceChange, PresenceOut, Waiting};
pub use typing::{TYPING_SEND_INTERVAL, TypingOut};
