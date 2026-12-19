//! `ChatActions` over `ClientHandle`.

use feat_chat::{ChatActions, SendRejected};
use gpui::App;
use owncord_client::types::{
    ChannelId, MessageAction, MessageId, SessionId, UserStatus, WindowKey,
};
use owncord_client::{ClientError, ClientHandle};
use owncord_viewmodel::VoiceControl;

use crate::connect_backend::ClientConnect;

/// The production chat actions: commands go to the client; Log out goes
/// through the sign-in backend, which owns the saved sign-ins.
#[derive(Clone)]
pub struct ClientChat(pub ClientHandle, pub ClientConnect);

impl ChatActions for ClientChat {
    fn send_message(
        &self,
        session: SessionId,
        channel: ChannelId,
        text: String,
        cx: &mut App,
    ) -> Result<(), SendRejected> {
        crate::idle::note_activity(&self.0, cx);
        // The local echo and its fate arrive through the deltas; the ticket
        // is for callers that wait on the outbox.
        self.0
            .send_message(session, channel, text)
            .map(drop)
            .map_err(|e| {
                tracing::warn!(error = %e, "message not queued");
                match e {
                    ClientError::Busy => SendRejected::Busy,
                    _ => SendRejected::NoSession,
                }
            })
    }

    fn message_action(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
        action: MessageAction,
        cx: &mut App,
    ) {
        crate::idle::note_activity(&self.0, cx);
        // The outcome shows through the deltas (a refusal puts the row back).
        if let Err(e) = self.0.message_action(session, channel, message, action) {
            tracing::warn!(error = %e, "message action not sent");
        }
    }

    fn load_older(&self, session: SessionId, window: WindowKey, _cx: &mut App) {
        if let Err(e) = self.0.load_older(session, window) {
            tracing::debug!(error = %e, "older page not asked for");
        }
    }

    fn load_newer(&self, session: SessionId, window: WindowKey, _cx: &mut App) {
        if let Err(e) = self.0.load_newer(session, window) {
            tracing::debug!(error = %e, "newer page not asked for");
        }
    }

    fn retry_now(&self, session: SessionId, _cx: &mut App) {
        if let Err(e) = self.0.retry_now(session) {
            tracing::debug!(error = %e, "retry not asked for");
        }
    }

    fn release_history(&self, session: SessionId, window: WindowKey, _cx: &mut App) {
        if let Err(e) = self.0.release_history(session, window) {
            tracing::debug!(error = %e, "history not released");
        }
    }

    fn join_voice(&self, session: SessionId, channel: ChannelId, _cx: &mut App) {
        if let Err(e) = self.0.join_voice(session, channel) {
            tracing::warn!(error = %e, "voice join not sent");
        }
    }

    fn leave_voice(&self, session: SessionId, _cx: &mut App) {
        self.0.leave_voice(session);
    }

    fn set_voice_control(&self, control: VoiceControl, _cx: &mut App) {
        match control {
            VoiceControl::Mute(muted) => self.0.set_voice_muted(muted),
            VoiceControl::Deafen(deafened) => self.0.set_voice_deafened(deafened),
        }
    }

    fn set_presence(
        &self,
        session: SessionId,
        status: Option<UserStatus>,
        custom_status: Option<String>,
        current: UserStatus,
        _cx: &mut App,
    ) {
        if let Err(e) = self.0.set_presence(session, status, custom_status, current) {
            tracing::warn!(error = %e, "status change not queued");
        }
    }

    fn log_out(&self, session: SessionId, cx: &mut App) {
        self.1.log_out(session, cx);
    }
}
