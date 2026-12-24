//! A join that did not go through.

use owncord_proto::payloads::CallEnd;
use owncord_proto::{RequestId, SessionId, WsErrorCode};
use owncord_voice_api::{DeviceSelection, VoiceOwner};
use tokio::time::Instant;

use super::cut_switch::{CUT_WITHIN, CutSwitch};
use super::{JoinWhy, Outstanding, State, VoiceNotice, VoiceOrchestrator};

impl VoiceOrchestrator {
    /// The join `request` was refused, or its connection dropped; `sent` when
    /// it went out.
    pub(super) fn on_join_failed(
        &self,
        st: &mut State,
        session: SessionId,
        held_here: Option<VoiceOwner>,
        (request, code, sent): (RequestId, Option<WsErrorCode>, bool),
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
        let joined = code == Some(WsErrorCode::AlreadyJoined);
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
        let cut = sent && code.is_none();
        if out.leave_on_refusal || (cut && held_here.is_none()) || (joined && !back) {
            Self::queue_leave(s, None, None);
        } else if cut {
            s.cut = Some(CutSwitch {
                join: out,
                until: Instant::now() + CUT_WITHIN,
            });
        }
        if back && joined {
            // Back to the call the user never left.
            return;
        }
        self.notify_user(Self::refusal(session, out, code));
    }

    /// What the user is told about a join that did not go through.
    pub(super) fn refusal(
        session: SessionId,
        out: Outstanding,
        code: Option<WsErrorCode>,
    ) -> VoiceNotice {
        match out.why {
            JoinWhy::Lost => VoiceNotice::Disconnected {
                session,
                channel: out.channel,
                end: code.map_or(CallEnd::Unsaid, CallEnd::Refused),
            },
            JoinWhy::User | JoinWhy::Moved => VoiceNotice::JoinRefused {
                session,
                channel: out.channel,
                code,
            },
        }
    }
}
