//! What the user shares in the call, who else shares a screen, and who watches
//! the user's own.

use std::collections::BTreeSet;
use std::sync::Arc;

use owncord_client::types::{CallStatus, ChannelId, ScreenSource, SoundShareState, UserId};

use super::{VoiceCall, VoiceRoster};

impl VoiceCall {
    /// The source picked last, which does not work, and the one before it,
    /// which is still shared.
    pub fn share_kept(&self) -> Option<(ScreenSource, ScreenSource)> {
        match &self.status {
            CallStatus::Held { media, .. } => media.share_kept,
            _ => None,
        }
    }

    /// The sound of the user's own shared screen.
    pub fn share_sound(&self) -> SoundShareState {
        match &self.status {
            CallStatus::Held { media, .. } => media.share_sound,
            _ => SoundShareState::Off,
        }
    }

    /// Sets who shares a screen in the call's channel, where the user is
    /// `me`; returns whether it changed.
    pub fn set_sharing(&mut self, sharing: BTreeSet<UserId>, me: Option<UserId>) -> bool {
        let own = me.filter(|me| sharing.contains(me));
        if *self.sharing == sharing && self.own_share == own {
            return false;
        }
        (self.sharing, self.own_share) = (Arc::new(sharing), own);
        true
    }

    /// Who watches the user's own screen; `None` while they share none.
    pub(super) fn viewers(&self) -> Option<BTreeSet<UserId>> {
        let me = self.own_share?;
        let others = self.others_watching();
        let watch = others.iter().filter(|w| w.user_ids.contains(&me));
        Some(watch.map(|w| w.user_id).collect())
    }
}

impl VoiceRoster {
    /// Everybody in `channel` who shares a screen.
    pub fn sharing(&self, channel: ChannelId) -> BTreeSet<UserId> {
        let rows = (self.rows.iter()).filter(|r| r.channel_id == channel && r.screenshare);
        rows.map(|r| r.user_id).collect()
    }
}
