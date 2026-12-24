//! A join that did not go through.

use std::time::Duration;

use owncord_proto::{RequestId, SessionId, WsErrorCode};
use owncord_voice_api::{DeviceSelection, VoiceOwner};
use tokio::time::Instant;

use super::cut_switch::{CUT_WITHIN, CutSwitch};
use super::{JoinWhy, Outstanding, State, VoiceNotice, VoiceOrchestrator};

/// How a join did not go through.
#[derive(Debug, Clone, Copy)]
pub(super) struct Failure {
    /// The refusal; `None` when no answer came, or one this build does not
    /// know.
    pub(super) code: Option<WsErrorCode>,
    /// It went out.
    pub(super) sent: bool,
    /// How long the server wants no other one.
    pub(super) retry_after: Option<Duration>,
}

impl Failure {
    /// It went out, and no answer comes.
    pub(super) const UNANSWERED: Self = Self {
        code: None,
        sent: true,
        retry_after: None,
    };

    /// The server may have taken the join.
    pub(super) fn unanswered(&self) -> bool {
        self.sent && self.code.is_none()
    }
}

impl VoiceOrchestrator {
    /// The join `request` was refused, or its connection dropped.
    pub(super) fn on_join_failed(
        &self,
        st: &mut State,
        session: SessionId,
        held_here: Option<VoiceOwner>,
        (request, failure): (RequestId, Failure),
        devices: DeviceSelection,
    ) {
        let attempt = st.attempt;
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        // Also for a join another replaced: no token is due for it.
        s.stay_refused(request);
        let Some(out) = s.outstanding.take_if(|o| o.request == request) else {
            return;
        };
        let back = held_here.is_some_and(|o| o.channel == out.channel);
        let joined = failure.code == Some(WsErrorCode::AlreadyJoined);
        if joined && !back && out.attempt == attempt {
            let spare = s.spare.take_if(|(_, t)| t.channel == out.channel);
            if let Some((answered, token)) = spare {
                if let Some(answered) = answered {
                    s.stay_granted(answered, Instant::now());
                }
                self.grant(st, session, out, token, devices);
                return;
            }
        }
        // Dropped with the connection, or joined with no token here:
        // the server may have the user in that channel, where nobody
        // would hear them.
        let cut = failure.unanswered();
        if out.leave_on_refusal || (cut && held_here.is_none()) || (joined && !back) {
            Self::queue_leave(s, None, None);
        } else if cut {
            s.cut = Some(CutSwitch {
                join: out,
                until: Instant::now() + CUT_WITHIN,
            });
        }
        self.join_over(st, session, out, failure);
    }

    /// The join `out` did not go through: one for a lost call may be tried
    /// again, and any other is over, which the user is told.
    pub(super) fn join_over(
        &self,
        st: &mut State,
        session: SessionId,
        out: Outstanding,
        failure: Failure,
    ) {
        if out.why == JoinWhy::Lost {
            self.lost_join_failed(st, session, out, failure);
            return;
        }
        let there = |o: VoiceOwner| o.session_id == session && o.channel == out.channel;
        if st.held.is_some_and(there) {
            // Back to the call the user never left.
            return;
        }
        self.notify_user(VoiceNotice::JoinRefused {
            session,
            channel: out.channel,
            code: failure.code,
        });
    }
}
