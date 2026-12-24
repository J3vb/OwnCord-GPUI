//! A call the server ended, and why.

use owncord_proto::payloads::CallEnd;
use owncord_proto::{ChannelId, SessionId, WsErrorCode};
use owncord_voice_api::{CallOwnership, DisconnectReason, VoiceOwner};
use tokio::time::Instant;

use super::{SAME_EVICTION, State, VoiceNotice, VoiceOrchestrator};

impl VoiceOrchestrator {
    /// `voice_disconnected`.
    pub(super) fn on_disconnected(
        &self,
        st: &mut State,
        session: SessionId,
        held_here: Option<VoiceOwner>,
        channel: Option<ChannelId>,
        end: CallEnd,
    ) {
        // The `voice_leave` broadcast may have ended the call just
        // before; a join sent since cleared that.
        let left = st
            .sessions
            .get_mut(&session)
            .and_then(|s| s.server_left.take())
            .map(|(channel, _)| channel);
        let lost = st.lost_call_of(session).map(|l| l.channel);
        let Some(of) = held_here.map(|o| o.channel).or(left).or(lost) else {
            return;
        };
        if channel.is_some_and(|c| c != of) {
            // Late: about a call left before this one.
            return;
        }
        // Not a call lost with the connection after all.
        st.forget_lost_call(session);
        let on_the_way = (st.sessions.get(&session)).is_some_and(|s| s.outstanding.is_some());
        if held_here.is_none() && on_the_way {
            // The user is on the way to another channel.
            return;
        }
        self.notify_user(VoiceNotice::Disconnected {
            session,
            channel: of,
            end,
        });
        // Ignored for the call unless this session holds it.
        let Some(owner) = held_here else { return };
        let (reason, ownership) = if end == CallEnd::OtherDevice {
            (
                DisconnectReason::MovedToOtherDevice,
                CallOwnership::ElsewhereOnAccount {
                    channel: channel.unwrap_or(owner.channel),
                },
            )
        } else {
            (DisconnectReason::RemovedByServer, CallOwnership::None)
        };
        self.end_by_server(st, session, owner, reason, ownership);
    }

    /// The server said that the user may not do something, about no request.
    pub(super) fn on_forbidden(
        &self,
        st: &mut State,
        session: SessionId,
        held_here: Option<VoiceOwner>,
    ) {
        let now = Instant::now();
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        // Without a call it is about something else.
        s.forbidden_at = held_here.map(|_| now);
        let left =
            (s.server_left).take_if(|(_, at)| now.saturating_duration_since(*at) < SAME_EVICTION);
        if let Some((channel, _)) = left {
            st.forget_lost_call(session);
            self.notify_user(VoiceNotice::Disconnected {
                session,
                channel,
                end: CallEnd::Refused(WsErrorCode::Forbidden),
            });
        }
    }
}
