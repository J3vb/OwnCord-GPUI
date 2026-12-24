//! Muted screens that stay muted the next time those people share.

use owncord_proto::{SessionId, UserId};

use super::super::VoiceOrchestrator;
use crate::peer_volumes::{PeerSound, ServerVolumes};

impl VoiceOrchestrator {
    fn volumes_of(&self, session: SessionId) -> Option<ServerVolumes> {
        (self.lock().sessions.get(&session)).map(|s| s.volumes.clone())
    }

    /// Mutes the screens of `users` that were muted in an earlier run, unless
    /// the user changed them in this one; on `session`'s server, or on that
    /// of the held call.
    pub fn recall_stream_mutes(&self, session: Option<SessionId>, users: &[UserId]) {
        let session = session.or_else(|| self.lock().held.map(|owner| owner.session_id));
        let Some(volumes) = session.and_then(|s| self.volumes_of(s)) else {
            return;
        };
        for user in users.iter().filter(|user| volumes.stream_muted(**user)) {
            let mut st = self.lock();
            let known = st.sounds.screens.entry((volumes.key(), *user));
            known.or_insert(PeerSound::DEFAULT.mute(true));
        }
    }

    /// Keeps for later runs whether the screen of `user` is muted.
    pub fn keep_stream_mute(&self, session: SessionId, user: UserId, muted: bool) {
        if let Some(volumes) = self.volumes_of(session) {
            volumes.set_stream_muted(user, muted);
        }
    }
}
