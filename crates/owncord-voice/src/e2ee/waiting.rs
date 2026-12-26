//! A member's wait for the first key: whom it waits for, and when it ends
//! without one.

use std::time::Instant;

use owncord_proto::UserId;
use owncord_voice_api::{E2eeFailure, KeyRole, PeerSecurity};

use super::{
    Action, E2eeMachine, FIRST_OFFER_WAIT, GIVE_UP_AFTER, KeySource, RETRY_OFFER_WAIT, Wait,
    enqueue, lowest_id,
};

impl<K: KeySource> E2eeMachine<K> {
    /// Whether `user`'s announce was checked and no key is exchanged with
    /// them.
    pub(crate) fn refuses(&self, user: UserId) -> bool {
        (self.join.as_ref())
            .is_some_and(|j| j.trust.contains_key(&user) && !j.peers.contains_key(&user))
    }

    /// The somebody else whose key this member waits for.
    fn awaited(&self) -> Option<UserId> {
        let j = self.join.as_ref().filter(|j| j.wait.is_some())?;
        Some(lowest_id(j, self.me)).filter(|user| *user != self.me)
    }

    /// The wait for the first key is over and none came. Nothing is sent or
    /// played without one, so this client goes on asking while somebody with
    /// a lower id is listed and does not answer: their connection may be
    /// gone, and the next one gives out the key once the server lets them go.
    pub(super) fn offer_missed(&mut self, now: Instant, wait: Wait, out: &mut Vec<Action>) {
        let ends = wait.since + GIVE_UP_AFTER;
        let next = if wait.retried {
            if let Some(holder) = self.untrusted_holder() {
                return self.fail_for(holder, out);
            }
            if self.awaited().is_none() || now >= ends {
                return self.fail(E2eeFailure::NoRoomKey, out);
            }
            FIRST_OFFER_WAIT
        } else {
            RETRY_OFFER_WAIT
        };
        self.send_announce(out);
        self.with_join(|j| {
            j.wait = Some(Wait {
                due: (now + next).min(ends),
                retried: true,
                ..wait
            });
        });
    }

    /// The standing of whoever holds the key, when it keeps this client from
    /// taking it.
    fn untrusted_holder(&self) -> Option<PeerSecurity> {
        let user = self.awaited().filter(|user| self.refuses(*user))?;
        self.join.as_ref()?.trust.get(&user).cloned()
    }

    fn fail_for(&mut self, holder: PeerSecurity, out: &mut Vec<Action>) {
        self.join = None;
        out.push(Action::ClearKeys);
        out.push(Action::HolderRefused(holder));
    }

    /// Says for whose key this client waits, once they did not answer the
    /// first time, and when that changes.
    pub(super) fn tell_awaited(&mut self, out: &mut Vec<Action>) {
        let retried = (self.join.as_ref()).is_some_and(|j| j.wait.is_some_and(|w| w.retried));
        let now = (self.awaited()).filter(|user| retried && !self.refuses(*user));
        if let Some(j) = &mut self.join
            && j.waits_for != now
        {
            j.waits_for = now;
            out.push(Action::WaitsFor(now));
        }
    }

    /// `user` is trusted from now on, after a time without. What they sent
    /// meanwhile was refused, so this member asks again.
    pub(super) fn trusted_after_all(&mut self, now: Instant, out: &mut Vec<Action>) {
        if self.role() != Some(KeyRole::Member) {
            return;
        }
        self.send_announce(out);
        self.with_join(|j| {
            if let Some(wait) = &mut j.wait {
                (wait.due, wait.retried) = (now + RETRY_OFFER_WAIT, true);
            }
        });
    }

    /// `users` speak and what arrives of them does not decrypt: they or this
    /// client may have another key. A member asks for the current one, the
    /// holder gives it to them again.
    pub(super) fn not_decrypted(&mut self, users: &[UserId], out: &mut Vec<Action>) {
        self.send_announce(out);
        let Some(j) = self.join.as_mut().filter(|j| j.role == KeyRole::Holder) else {
            return;
        };
        for user in users {
            if j.peers.contains_key(user) {
                enqueue(j, *user, false);
            }
        }
    }
}
