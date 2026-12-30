//! Telling the servers that the computer woke up.

use super::*;

impl ClientHandle {
    /// The computer slept for about `asleep` and woke up: every session
    /// gives up a connection the server has closed meanwhile and dials at
    /// once (section 4.5). To be told once per sleep.
    pub fn woke(&self, asleep: Duration) {
        let handles: Vec<SessionHandle> = lock(&self.inner.registry)
            .sessions
            .values()
            .map(|e| e.session.handle())
            .collect();
        for h in handles {
            let _ = h.command(SessionCommand::Woke { asleep });
        }
    }
}
