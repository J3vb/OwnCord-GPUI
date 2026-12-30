//! Which account each live session signed in as, and how one session takes the
//! place of another. The entry of a session is taken once: whoever gets it ends
//! the session.

use super::*;
use crate::flow::RESUME_RETRY;

impl ClientHandle {
    /// Notes what `session` signed in as, until it is taken or torn down.
    pub(crate) fn note_sign_in(&self, session: SessionId, live: Live) {
        lock(&self.inner.registry).sign_ins.insert(session, live);
    }

    /// What `session`, or the one that took its place, signed in as; `None`
    /// once it is not live.
    pub(crate) fn sign_in_of(&self, session: SessionId) -> Option<Live> {
        let reg = lock(&self.inner.registry);
        reg.sign_ins.get(&reg.now(session)).cloned()
    }

    /// [`Self::sign_in_of`], once, with the session it is about: whoever gets
    /// it ends that session.
    pub(crate) fn take_sign_in(&self, session: SessionId) -> Option<(SessionId, Live)> {
        let mut reg = lock(&self.inner.registry);
        let session = reg.now(session);
        Some((session, reg.sign_ins.remove(&session)?))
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

    /// Ends `session` for the one that takes its place, and leaves its entry
    /// until [`Self::take_place`]: the user can still end the sign-in
    /// meanwhile. `false` when they did already; nothing was ended then.
    pub(crate) async fn make_place(&self, session: SessionId) -> bool {
        let left = {
            let mut reg = lock(&self.inner.registry);
            if !reg.sign_ins.contains_key(&session) {
                return false;
            }
            self.leave_registry(&mut reg, session)
        };
        if let Some(left) = left {
            let kind = TeardownKind::SwitchServer;
            self.finish_teardown(session, kind, None, left).await;
        }
        true
    }

    /// Notes that `new` signed in as `live`, in the place of `old`. `false`,
    /// and nothing noted, when the user ended the sign-in of `old` meanwhile.
    pub(crate) fn take_place(&self, old: SessionId, new: SessionId, live: Live) -> bool {
        let mut reg = lock(&self.inner.registry);
        if reg.sign_ins.remove(&old).is_none() {
            return false;
        }
        reg.sign_ins.insert(new, live);
        reg.replaced.insert(old, new);
        true
    }

    /// Waits (bounded) until a teardown of `session` that runs is over;
    /// whether it is. At quit nobody acknowledges it any more.
    pub(crate) async fn ended(&self, session: SessionId) -> bool {
        let gone = |reg: &Registry| reg.barriers.values().all(|s| *s != session);
        if self.inner.shutting_down.load(Ordering::SeqCst) {
            return gone(&lock(&self.inner.registry));
        }
        self.barrier_gone(gone).await
    }

    /// Drops the entry of `session` if it ended for one that never came.
    pub(crate) fn drop_place(&self, session: SessionId) {
        let mut reg = lock(&self.inner.registry);
        if !reg.sessions.contains_key(&session) {
            reg.sign_ins.remove(&session);
        }
    }
}
