//! What the user's own microphone does in the call.

use owncord_client::types::{CallMedia, CallStatus};

use super::{Talk, VoiceCall, call_channel};

/// What the user's own microphone is doing, for its button: the first that
/// applies, as the current client's `micControlState` orders them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnMic {
    /// Muted by a moderator, or deafened, which closes the microphone too.
    MutedByModerator,
    /// In the AFK channel, where nobody speaks.
    AfkLocked,
    /// The user has no right to speak in the channel.
    NotAllowed,
    /// No microphone of this computer works: the user only listens.
    NoMicrophone,
    /// Muted by the user.
    Muted,
    /// It could not be sent to the call, and is tried again.
    NotSent,
    /// Closed until the push-to-talk key goes down.
    WaitsForKey,
    /// The user's to speak with.
    Open,
}

impl OwnMic {
    /// Whether nothing the user presses opens it.
    #[must_use]
    pub fn locked(self) -> bool {
        matches!(
            self,
            Self::MutedByModerator | Self::AfkLocked | Self::NotAllowed | Self::NoMicrophone
        )
    }

    /// Whether speaking, or the push-to-talk key, is heard.
    #[must_use]
    pub fn is_users(self) -> bool {
        matches!(self, Self::WaitsForKey | Self::Open)
    }
}

impl VoiceCall {
    /// The call is in its server's AFK channel.
    pub(super) fn in_afk(&self) -> bool {
        call_channel(&self.status)
            .is_some_and(|(s, c)| self.afk.get(&s).is_some_and(|afk| afk.contains(&c)))
    }

    /// What the engine reported for the held call.
    fn media(&self) -> Option<&CallMedia> {
        match &self.status {
            CallStatus::Held { media, .. } => Some(media),
            _ => None,
        }
    }

    /// The user's own microphone.
    pub fn own_mic(&self) -> OwnMic {
        if self.moderation.muted || self.moderation.deafened {
            OwnMic::MutedByModerator
        } else if self.in_afk() {
            OwnMic::AfkLocked
        } else if self.media().is_some_and(|m| m.listen_only) {
            OwnMic::NotAllowed
        } else if self.media().is_some_and(|m| m.no_microphone) {
            OwnMic::NoMicrophone
        } else if self.controls.muted() {
            OwnMic::Muted
        } else if self.media().is_some_and(|m| m.mic_not_sent) {
            OwnMic::NotSent
        } else if self.talk == Talk::Closed && self.status != CallStatus::Idle {
            OwnMic::WaitsForKey
        } else {
            OwnMic::Open
        }
    }
}
