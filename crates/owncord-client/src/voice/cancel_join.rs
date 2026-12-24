//! The user takes a join back while it waits for its answer.

use owncord_proto::{ChannelId, SessionId};

use super::{JoinWhy, VoiceOrchestrator};

impl VoiceOrchestrator {
    /// Gives up the join of `channel` that the user asked for on `session`,
    /// if it still waits for its answer. A call held meanwhile goes on.
    ///
    /// The server may have made the join by now, so it is told where the user
    /// belongs: in the call of that server the join was to replace (it says
    /// that the user is there already, or takes them back), else in none.
    pub(crate) fn cancel_join(&self, session: SessionId, channel: ChannelId) {
        let mut st = self.lock();
        let held = st.held.filter(|o| o.session_id == session);
        let Some(s) = (st.sessions.get_mut(&session)).filter(|s| {
            s.outstanding
                .is_some_and(|o| o.channel == channel && o.why == JoinWhy::User)
        }) else {
            return;
        };
        // The server can have ended that call for the join already.
        let from = held.map(|o| o.channel).or(s.server_left.map(|(c, _)| c));
        let handle = s.handle.clone();
        let leaves = usize::from(s.leave_unsent);
        let back = from.is_some_and(|from| {
            handle.reserve(1 + leaves).is_ok_and(|mut room| {
                Self::send_join(&mut st, session, from, JoinWhy::Back, None, &mut room).is_ok()
            })
        });
        if !back && let Some(s) = st.sessions.get_mut(&session) {
            // A token that still comes is one of a join that was given up.
            s.outstanding = None;
            if from.is_none() {
                Self::queue_leave(s, None, None);
            }
        }
        self.release(st);
    }
}
