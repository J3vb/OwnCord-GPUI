//! A switch to another channel whose answer went with the connection.

use std::time::Duration;

use owncord_proto::{ChannelId, SessionId};
use owncord_voice_api::{CallOwnership, DisconnectReason, VoiceOwner};
use tokio::time::Instant;

use super::join_refused::Failure;
use super::{Outstanding, REPLAY_WINDOW, SessionVoice, State, VoiceOrchestrator};

/// How long a switch whose answer went with the connection can still show in
/// what the server says: it keeps the call of a dropped connection for 15
/// seconds. The user can be in that channel on another device after that.
pub(super) const CUT_WITHIN: Duration = Duration::from_secs(30);
/// The same for a PC that slept, whose monotonic clock can stand still: told
/// by how long the server was not heard, which is up to a minute more.
const CUT_AWAY: Duration = Duration::from_secs(90);

/// A switch whose connection dropped before the answer came, or a join of the
/// lost call that got no answer: the server may have made it.
#[derive(Debug, Clone, Copy)]
pub(super) struct CutSwitch {
    pub(super) join: Outstanding,
    /// When nothing the server says is about it any more.
    pub(super) until: Instant,
}

impl State {
    /// The server has the user of `session` in `channel`: the switch to it
    /// that the connection cut off, if there is one and the user is not on
    /// the way to another call since.
    pub(super) fn take_cut(
        &mut self,
        session: SessionId,
        channel: ChannelId,
    ) -> Option<Outstanding> {
        if self.sessions.values().any(|s| s.outstanding.is_some()) {
            return None;
        }
        let now = Instant::now();
        (self.sessions.get_mut(&session)?.cut)
            .take_if(|c| c.join.channel == channel && now < c.until)
            .map(|c| c.join)
    }
}

impl SessionVoice {
    /// The connection is back after `away`: too long for what the server says
    /// to be about a switch that the drop cut off?
    pub(super) fn forget_old_cut(&mut self, away: Duration) {
        self.cut.take_if(|_| away > CUT_AWAY);
    }

    /// The connection is back: what the server did with a switch it cut off
    /// follows now, or never.
    pub(super) fn cut_is_told(&mut self, now: Instant) {
        if let Some(c) = self.cut.as_mut() {
            c.until = c.until.min(now + REPLAY_WINDOW);
        }
    }
}

impl VoiceOrchestrator {
    /// The server switched the held call `owner` to the channel of `join`, and
    /// its token went with the connection: joins that channel anew, after a
    /// leave, or the server would refuse it as joined already.
    pub(super) fn finish_switch(&self, st: &mut State, owner: VoiceOwner, join: Outstanding) {
        let (session, channel) = (owner.session_id, join.channel);
        self.end_by_server(
            st,
            session,
            owner,
            DisconnectReason::UserLeft,
            CallOwnership::None,
        );
        let Some(handle) = st.sessions.get(&session).map(|s| s.handle.clone()) else {
            return;
        };
        let sent = handle.reserve(2).is_ok_and(|mut room| {
            if let Some(s) = st.sessions.get_mut(&session) {
                // Its `voice_leave` may trail the new token.
                s.note_stay(join.request, channel);
                s.answered_up_to(s.stays.len() - 1);
                Self::queue_leave(s, None, Some(&mut room));
            }
            Self::send_join(st, session, channel, join.why, None, &mut room).is_ok()
        });
        if !sent {
            if let Some(s) = st.sessions.get_mut(&session) {
                Self::queue_leave(s, None, None);
            }
            self.join_over(st, session, join, Failure::UNANSWERED);
        }
    }
}
