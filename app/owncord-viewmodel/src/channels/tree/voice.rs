//! A user of a voice channel as the tree lists them.

use std::sync::Arc;

use owncord_client::types::UserId;

use crate::call::identity::Shield;

/// A user in a voice channel, as the tree lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceParticipant {
    /// The user.
    pub user: UserId,
    /// Display name.
    pub name: Arc<str>,
    /// Speaking now (the speaking ring).
    pub speaking: bool,
    /// Their camera is on.
    pub camera: bool,
    /// They share their screen.
    pub live: bool,
    /// They share music, in the user's own call.
    pub music: bool,
    /// The user listens to it.
    pub heard: bool,
    /// What they play or listen to, under their name (UI-182).
    pub doing: Option<Doing>,
    /// Muted or deafened; `None` for neither.
    pub silence: Option<Silence>,
    /// How far their identity is trusted, in the user's own call.
    pub shield: Option<Shield>,
}

/// What a participant does beside the call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Doing {
    /// Plays this game.
    Game(Arc<str>),
    /// Listens to this song.
    Song(Arc<str>),
}

/// A participant's mute or deafen as their row shows it (UI-56): one icon,
/// a deafen before a mute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Silence {
    /// The deafen icon, not the mute one.
    pub deafened: bool,
    /// What a moderator did: the icon is red and says so.
    pub by_moderator: Option<ModeratorAct>,
}

/// What a moderator took from a participant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeratorAct {
    /// Their microphone.
    Muted,
    /// Their hearing too.
    Deafened,
}
