//! The user's own mute and deafen (UI-13), a moderator's, and what keeps the
//! microphone closed.
//!
//! The mute and deafen policy follows J3vb/OwnCord (AGPL-3.0)
//! `Client/src/pages/main-page/VoiceCallbacks.ts` (`onMuteToggle`,
//! `onDeafenToggle`).

use std::time::Duration;

/// One change of the user's own voice controls, sent to the client in
/// order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceControl {
    /// Mute or unmute the microphone.
    Mute(bool),
    /// Deafen or undeafen.
    Deafen(bool),
}

/// A moderator's mute or deafen of this user in the held call (the
/// server's row); the user cannot lift either.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Moderation {
    /// Muted by a moderator.
    pub muted: bool,
    /// Deafened by a moderator.
    pub deafened: bool,
}

/// Push-to-talk as the call shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Talk {
    /// Not in use: the sensitivity decides when the microphone sends.
    #[default]
    Off,
    /// The key holds the microphone open.
    Open,
    /// The microphone waits for the key.
    Closed,
}

/// What the user's own microphone is doing, for its button: the first that
/// applies, as the current client's `micControlState` orders them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnMic {
    /// Muted by a moderator.
    MutedByModerator,
    /// In the AFK channel, where nobody speaks.
    AfkLocked,
    /// Muted by the user.
    Muted,
    /// Closed until the push-to-talk key goes down.
    WaitsForKey,
    /// The user's to speak with.
    Open,
}

impl OwnMic {
    /// Whether nothing the user presses opens it.
    #[must_use]
    pub fn locked(self) -> bool {
        matches!(self, Self::MutedByModerator | Self::AfkLocked)
    }

    /// Whether speaking, or the push-to-talk key, is heard.
    #[must_use]
    pub fn is_users(self) -> bool {
        matches!(self, Self::WaitsForKey | Self::Open)
    }
}

/// The user's own mute and deafen (the user bar's buttons). They hold in
/// and out of a call and carry into the next one (D-59).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SelfVoice {
    muted: bool,
    deafened: bool,
    /// The user had muted before deafening: undeafening keeps that mute.
    muted_before_deafen: bool,
}

impl SelfVoice {
    /// The controls an earlier run saved. A deafen mutes, as the deafen
    /// button does.
    pub fn saved(muted: bool, deafened: bool, muted_before_deafen: bool) -> Self {
        Self {
            muted: muted || deafened,
            deafened,
            muted_before_deafen,
        }
    }

    /// These controls and `other` together: what either has off stays off.
    #[must_use]
    pub fn joined(self, other: Self) -> Self {
        Self {
            muted: self.muted || other.muted,
            deafened: self.deafened || other.deafened,
            muted_before_deafen: self.muted_before_deafen
                || other.muted_before_deafen
                || (self.muted && !self.deafened && other.deafened),
        }
    }

    /// Undeafening keeps the mute.
    pub fn muted_before_deafen(&self) -> bool {
        self.muted_before_deafen
    }

    /// The microphone is muted (deafening mutes it too).
    pub fn muted(&self) -> bool {
        self.muted
    }

    /// Deafened.
    pub fn deafened(&self) -> bool {
        self.deafened
    }

    /// The mic button: unmuting while deafened also undeafens. Nothing
    /// changes under a moderator's mute.
    pub fn toggle_mute(&mut self, moderation: Moderation) -> Vec<VoiceControl> {
        if moderation.muted {
            return Vec::new();
        }
        if self.muted {
            self.muted = false;
            let mut out = vec![VoiceControl::Mute(false)];
            if self.deafened && !moderation.deafened {
                self.deafened = false;
                self.muted_before_deafen = false;
                out.push(VoiceControl::Deafen(false));
            }
            out
        } else {
            self.muted = true;
            vec![VoiceControl::Mute(true)]
        }
    }

    /// The deafen button: deafening mutes the microphone too; undeafening
    /// unmutes it again unless the user had muted before. Nothing changes
    /// under a moderator's deafen.
    pub fn toggle_deafen(&mut self, moderation: Moderation) -> Vec<VoiceControl> {
        if moderation.deafened {
            return Vec::new();
        }
        if self.deafened {
            self.deafened = false;
            let mut out = vec![VoiceControl::Deafen(false)];
            // Also under a moderator's mute, which holds by itself: this
            // mute came with the deafen and goes with it.
            if !self.muted_before_deafen {
                self.muted = false;
                out.push(VoiceControl::Mute(false));
            }
            self.muted_before_deafen = false;
            out
        } else {
            self.muted_before_deafen = self.muted;
            self.deafened = true;
            let mut out = vec![VoiceControl::Deafen(true)];
            if !self.muted {
                self.muted = true;
                out.push(VoiceControl::Mute(true));
            }
            out
        }
    }
}

/// Mute and deafen toggles allowed per [`TOGGLE_WINDOW`], together: the
/// server takes two `voice_mute` and two `voice_deafen` a second, and one
/// toggle sends at most one of each (the current client's
/// `RateLimiter(2, 1000)`).
pub const TOGGLES_PER_WINDOW: usize = 2;

/// See [`TOGGLES_PER_WINDOW`].
pub const TOGGLE_WINDOW: Duration = Duration::from_secs(1);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_undeafen_under_a_moderators_mute_leaves_no_mute_behind() {
        let free = Moderation::default();
        let muted = Moderation {
            muted: true,
            deafened: false,
        };
        let mut v = SelfVoice::default();
        let _ = v.toggle_deafen(free);
        assert_eq!(
            v.toggle_deafen(muted),
            [VoiceControl::Deafen(false), VoiceControl::Mute(false)]
        );
        assert!(!v.muted());
    }

    #[test]
    fn mute_and_deafen_follow_the_current_client() {
        let free = Moderation::default();
        let mut v = SelfVoice::default();
        // Deafen mutes too; undeafen unmutes again.
        assert_eq!(
            v.toggle_deafen(free),
            [VoiceControl::Deafen(true), VoiceControl::Mute(true)]
        );
        assert!(v.muted() && v.deafened());
        assert_eq!(
            v.toggle_deafen(free),
            [VoiceControl::Deafen(false), VoiceControl::Mute(false)]
        );
        assert!(!v.muted() && !v.deafened());
        // A mute from before the deafen stays after it.
        assert_eq!(v.toggle_mute(free), [VoiceControl::Mute(true)]);
        assert_eq!(v.toggle_deafen(free), [VoiceControl::Deafen(true)]);
        assert_eq!(v.toggle_deafen(free), [VoiceControl::Deafen(false)]);
        assert!(v.muted() && !v.deafened());
        // Unmuting while deafened undeafens too.
        assert_eq!(v.toggle_mute(free), [VoiceControl::Mute(false)]);
        let _ = v.toggle_deafen(free);
        assert_eq!(
            v.toggle_mute(free),
            [VoiceControl::Mute(false), VoiceControl::Deafen(false)]
        );
        // A moderator's mute or deafen is not the user's to lift.
        let modded = Moderation {
            muted: true,
            deafened: false,
        };
        assert!(v.toggle_mute(modded).is_empty());
        let _ = v.toggle_deafen(free);
        let deafened_by_mod = Moderation {
            muted: false,
            deafened: true,
        };
        assert!(v.toggle_deafen(deafened_by_mod).is_empty());
        assert_eq!(v.toggle_mute(deafened_by_mod), [VoiceControl::Mute(false)]);
        assert!(v.deafened(), "the moderator's deafen stays");
    }
}
