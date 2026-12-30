//! Something this device shares: what the server was last told of it on this
//! connection, and when a refusal makes it worth telling again. The game and
//! the song both go by it.
//!
//! - It belongs to the connection, so each sign-in starts at nothing.
//! - A refusal is never shown. One that says "not now" is forgotten, and the
//!   next word of the app sends whatever holds then; after any other the frame
//!   goes out again only when what is shared changes.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/lib/presence/gameActivity.ts` and
//! `Client/src/lib/presence/musicActivity.ts`.

use std::collections::VecDeque;

use owncord_proto::{RequestId, WsErrorCode};

/// Frames kept to know a refusal by.
const MAX_TRACKED: usize = 8;

/// What the server shows for this connection.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) enum Told<K> {
    #[default]
    Nothing,
    /// What makes the shown thing itself: with another key it is another one.
    Shown(K),
    /// The last frame was refused for now.
    Unknown,
}

/// What the server knows of one shared thing.
pub(super) struct Out<K> {
    told: Told<K>,
    /// The server shows such things now.
    on: bool,
    sent: VecDeque<RequestId>,
}

impl<K> Default for Out<K> {
    fn default() -> Self {
        Self {
            told: Told::Nothing,
            on: false,
            sent: VecDeque::new(),
        }
    }
}

impl<K: PartialEq> Out<K> {
    /// A new connection: the server knows of nothing.
    pub(super) fn signed_in(&mut self) {
        self.told = Told::Nothing;
        self.sent.clear();
    }

    /// Whether the server shows such things. Turning it off clears them there,
    /// so nothing is sent for it. Returns whether that changed.
    pub(super) fn server_shows(&mut self, on: bool) -> bool {
        if self.on == on {
            return false;
        }
        self.on = on;
        self.told = Told::Nothing;
        true
    }

    /// What the server was told; `None` while it shows no such things.
    pub(super) fn told(&self) -> Option<&Told<K>> {
        self.on.then_some(&self.told)
    }

    /// The frame `id` told it `shown`, `None` for a clear.
    pub(super) fn sent(&mut self, id: RequestId, shown: Option<K>) {
        self.told = shown.map_or(Told::Nothing, Told::Shown);
        if self.sent.len() == MAX_TRACKED {
            self.sent.pop_front();
        }
        self.sent.push_back(id);
    }

    /// The server refused `id`. Returns whether it was one of ours.
    pub(super) fn refused(&mut self, id: RequestId, code: Option<WsErrorCode>) -> bool {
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

/// A text as the server will show it: trimmed and cut at its limit.
pub(super) fn cut(text: &str, max: usize) -> String {
    let cut: String = text.trim().chars().take(max).collect();
    cut.trim_end().to_owned()
}
