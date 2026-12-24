//! How a connection that was up is gone.

use owncord_client::types::ConnectionState;

use super::Lost;

impl Lost {
    /// What `state` says of a connection that was up before.
    pub(super) fn of(state: &ConnectionState) -> Option<Self> {
        match state {
            ConnectionState::Connecting { .. } => Some(Self::Dialling),
            ConnectionState::Reconnecting {
                retry_at,
                can_retry_now,
                ..
            } => Some(Self::Waiting {
                at: *retry_at,
                can_retry_now: *can_retry_now,
            }),
            ConnectionState::Connected {
                restart_at: Some(at),
                ..
            } => Some(Self::Restarting { at: *at }),
            ConnectionState::ServerBusy => Some(Self::Busy),
            ConnectionState::Unreadable { retry_at } => Some(Self::Unreadable { at: *retry_at }),
            _ => None,
        }
    }

    /// Whether nothing reaches the server: not while a restart is only
    /// announced.
    pub fn is_offline(self) -> bool {
        !matches!(self, Self::Restarting { .. })
    }
}
