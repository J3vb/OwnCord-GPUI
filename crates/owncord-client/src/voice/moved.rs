//! A user the server moves to another voice channel.

use owncord_proto::{ChannelId, SessionId, UserId};
use owncord_voice_api::VoiceOwner;

use super::{SessionVoice, State, VoiceNotice, VoiceOrchestrator};

impl VoiceOrchestrator {
    /// `voice_moved`: where to, who did it, and whether the user was idle.
    pub(super) fn on_moved(
        &self,
        st: &mut State,
        session: SessionId,
        held_here: Option<VoiceOwner>,
        (to, by, afk): (ChannelId, Option<UserId>, bool),
    ) {
        let waiting = st
            .sessions
            .get_mut(&session)
            .and_then(|s| s.outstanding.as_mut());
        if let Some(owner) = held_here
            && waiting.is_some()
        {
            // Out of the held call the user joined a channel that
            // hands out rooms: the switch goes on to theirs, unless
            // it is the one they are in.
            if owner.channel == to {
                if let Some(s) = st.sessions.get_mut(&session) {
                    s.outstanding = None;
                }
            } else {
                self.rejoin(st, session, None, to);
            }
            return;
        }
        // A move is a server-side leave, then a rejoin by the client.
        let lost = st.forget_lost_call(session);
        let left = st
            .sessions
            .get_mut(&session)
            .and_then(SessionVoice::take_server_left);
        let outstanding = st
            .sessions
            .get(&session)
            .is_some_and(|s| s.outstanding.is_some());
        let moved = held_here.is_some() || left.is_some() || lost;
        if (moved || outstanding) && self.rejoin(st, session, held_here, to) {
            if moved {
                self.notify_user(VoiceNotice::Moved {
                    session,
                    to,
                    by,
                    afk,
                });
            }
            if let Some(o) = st
                .sessions
                .get_mut(&session)
                .and_then(|s| s.outstanding.as_mut())
            {
                // Without a call before it, this is the user's own
                // click on a join-to-create channel.
                o.moved = moved;
            }
        }
    }
}
