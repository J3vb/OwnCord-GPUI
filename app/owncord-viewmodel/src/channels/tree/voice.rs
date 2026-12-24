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
    /// Muted or deafened; `None` for neither.
    pub silence: Option<Silence>,
    /// How far their identity is trusted, in the user's own call.
    pub shield: Option<Shield>,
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
