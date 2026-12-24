//! Which account each live session signed in as.

use super::*;
use crate::flow::RESUME_RETRY;

impl ClientHandle {
    /// Notes what `session` signed in as, until it is taken or torn down.
    pub(crate) fn note_sign_in(&self, session: SessionId, live: Live) {
        lock(&self.inner.registry).sign_ins.insert(session, live);
    }

    /// What `session` signed in as; `None` once it is not live.
    pub(crate) fn sign_in_of(&self, session: SessionId) -> Option<Live> {
        lock(&self.inner.registry).sign_ins.get(&session).cloned()
    }

    /// [`Self::sign_in_of`], once: whoever gets it ends the session.
    pub(crate) fn take_sign_in(&self, session: SessionId) -> Option<Live> {
        lock(&self.inner.registry).sign_ins.remove(&session)
    }

    /// Takes every live sign-in of the saved server `key`, oldest first.
    pub(crate) fn take_sign_ins_for(&self, key: &str) -> Vec<SessionId> {
        let mut reg = lock(&self.inner.registry);
        let mut sessions: Vec<SessionId> = (reg.sign_ins.iter())
            .filter(|(_, l)| l.key == key)
            .map(|(id, _)| *id)
            .collect();
        sessions.sort_unstable_by_key(|s| s.get());
        for session in &sessions {
            reg.sign_ins.remove(session);
        }
        sessions
    }

    /// The user no longer trusts the certificate of the server `key`: a
    /// connection made with it ends, and the next dial asks.
    pub fn certificate_forgotten(&self, key: &str) {
        let live: Vec<SessionId> = (lock(&self.inner.registry).sign_ins.iter())
            .filter(|(_, l)| l.key == key)
            .map(|(id, _)| *id)
            .collect();
        for session in live {
            let (client, stop) = (self.clone(), self.inner.root.clone());
            // detached: ends once told, with the session or with the client; without
            // it the open connection stays until it drops.
            self.inner.runtime.spawn(async move {
                // A full queue is tried until it takes this: nothing else
                // ends the connection.
                while let Ok(handle) = client.session_handle(session)
                    && handle.command(SessionCommand::CertForgotten).is_err()
                    && !stop.is_cancelled()
                {
                    tokio::time::sleep(RESUME_RETRY).await;
                }
            });
        }
    }

    /// Whether the saved server `key` has a live sign-in.
    pub(crate) fn is_signed_in_to(&self, key: &str) -> bool {
        let reg = lock(&self.inner.registry);
        reg.sign_ins.values().any(|l| l.key == key)
    }

    /// Whether `user` has a live sign-in at the saved server `key`.
    pub(crate) fn is_signed_in_as(&self, key: &str, user: UserId) -> bool {
        let reg = lock(&self.inner.registry);
        (reg.sign_ins.values()).any(|l| l.user == Some(user) && l.key == key)
    }
}
