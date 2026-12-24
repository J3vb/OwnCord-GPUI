//! A call the server ended, and why.

use owncord_proto::payloads::CallEnd;
use owncord_proto::{ChannelId, SessionId, WsErrorCode};
use owncord_voice_api::{CallOwnership, DisconnectReason, VoiceOwner};
use tokio::time::Instant;

use super::{JoinWhy, SAME_EVICTION, State, VoiceNotice, VoiceOrchestrator};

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
        let Some(of) = held_here.map(|o| o.channel).or(left) else {
            return;
        };
        if channel.is_some_and(|c| c != of) {
            // Late: about a call left before this one.
            return;
        }
        if let Some(s) = st.sessions.get_mut(&session) {
            // Not a call lost with the connection after all.
            s.outstanding.take_if(|o| o.why == JoinWhy::Lost);
            if held_here.is_none() && s.outstanding.is_some() {
                // The user is on the way to another channel.
                return;
            }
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
            self.notify_user(VoiceNotice::Disconnected {
                session,
                channel,
                end: CallEnd::Refused(WsErrorCode::Forbidden),
            });
        }
    }
}
