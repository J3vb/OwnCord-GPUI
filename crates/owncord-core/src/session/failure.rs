//! What shows when a session's task panics.

use tokio::sync::watch;

use super::ConnectionState;
use crate::error::TerminalReason;

/// Shows the session as ended when its task panics: nobody waits for the
/// task before teardown, so its last state would stay on screen.
pub(super) struct FailureWatch(watch::Sender<ConnectionState>);

impl Drop for FailureWatch {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0
                .send_replace(ConnectionState::Terminal(TerminalReason::Failed));
        }
    }
}

impl FailureWatch {
    pub(super) fn new(state: watch::Sender<ConnectionState>) -> Self {
        Self(state)
    }
}
