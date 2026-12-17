//! `ChatActions` over `ClientHandle`.

use feat_chat::ChatActions;
use gpui::App;
use owncord_client::ClientHandle;
use owncord_client::types::{ChannelId, SessionId, WindowKey};

/// The production chat actions.
#[derive(Clone)]
pub struct ClientChat(pub ClientHandle);

impl ChatActions for ClientChat {
    fn send_message(&self, session: SessionId, channel: ChannelId, text: String, _cx: &mut App) {
        // The local echo and its fate arrive through the deltas; the ticket
        // is for callers that wait on the outbox.
        if let Err(e) = self.0.send_message(session, channel, text) {
            tracing::warn!(error = %e, "message not queued");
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

    fn release_history(&self, session: SessionId, window: WindowKey, _cx: &mut App) {
        if let Err(e) = self.0.release_history(session, window) {
            tracing::debug!(error = %e, "history not released");
        }
    }
}
