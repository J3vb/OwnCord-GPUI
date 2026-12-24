//! What the saved server list learns from a sign-in (section 4.9).

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use owncord_proto::{SessionId, UserId};

use super::SignIns;
use crate::flow::Target;
use crate::types::ConnectionState;

/// Unix seconds.
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

impl SignIns {
    /// Saves the server that just connected. A list that cannot take it is
    /// logged, not shown: the session runs either way.
    pub(super) fn remember(
        &self,
        target: &Target,
        address: &str,
        username: &str,
        user: Option<UserId>,
    ) {
        let key = target.key().as_str();
        if let Err(e) = (self.profiles).remember(key, address, username, user, now()) {
            tracing::warn!(error = %e, "the server was not added to the saved list");
        }
    }

    /// `session` was started without asking the server `key` (D-563): the
    /// list says when `user` was connected last once the server let it in.
    pub(super) fn remember_answer(&self, session: SessionId, key: &str, user: Option<UserId>) {
        let Some((mut state, user)) = self.client.connection_state(session).ok().zip(user) else {
            return;
        };
        let (profiles, key) = (Arc::clone(&self.profiles), key.to_owned());
        // detached: ends with the session at the latest; a panic leaves the time of
        // the last run in the list.
        tokio::spawn(async move {
            let up = |s: &ConnectionState| matches!(s, ConnectionState::Connected { .. });
            if state.wait_for(up).await.is_ok() {
                profiles.connected(&key, user, now());
            }
        });
    }
}
