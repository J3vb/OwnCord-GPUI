//! Announces: this client's own and the check of the others'
//! (`e2eeAnnounce.ts`, `e2eePeerState.ts`).

use std::sync::Arc;
use std::time::Instant;

use owncord_crypto::{EphemeralKey, EphemeralPublic, KeySlot};
use owncord_proto::UserId;
use owncord_voice_api::{E2eeFailure, KeyRole, OutboundSignal, PeerAnnounce, PeerSecurity};

use super::{
    Action, E2eeMachine, KeySource, MAX_PEERS, Peer, enqueue, replaced_or_new, retire, trust,
};

impl<K: KeySource> E2eeMachine<K> {
    /// A new ephemeral key and the announce of it.
    pub(super) fn new_announce(&mut self) -> Result<(EphemeralKey, OutboundSignal), E2eeFailure> {
        let ephemeral = self.keys.ephemeral().map_err(|_| E2eeFailure::NoRoomKey)?;
        let signature = self
            .identity
            .sign_announce(self.me, ephemeral.public())
            .map_err(|_| E2eeFailure::BadFormat)?;
        let announce = OutboundSignal::Announce {
            public_key: Arc::from(ephemeral.public().to_base64()),
            signature: Arc::from(signature.to_base64()),
            identity_public_key: Arc::from(self.identity.public().to_base64()),
            video_decode: self.video_decode.clone(),
            key_slots: true,
            bound_offers: true,
        };
        Ok((ephemeral, announce))
    }

    pub(super) fn send_announce(&mut self, out: &mut Vec<Action>) {
        if let Some(j) = &self.join {
            out.push(Action::Send(j.announce.clone()));
        }
    }

    pub(super) fn announce(&mut self, now: Instant, mut a: PeerAnnounce, out: &mut Vec<Action>) {
        if a.user == self.me {
            return;
        }
        // Kept in one spelling.
        if let Ok(key) = EphemeralPublic::from_base64(&a.public_key) {
            a.public_key = Arc::from(key.to_base64());
        }
        let Some(j) = self.join.as_mut() else { return };
        if j.retired
            .iter()
            .any(|(u, k)| *u == a.user && **k == *a.public_key)
        {
            return;
        }
        if !j.announces.contains_key(&a.user) && j.announces.len() >= MAX_PEERS {
            return;
        }
        let user = a.user;
        j.announces.insert(user, a);
        self.recheck(now, user, out);
    }

    /// Checks what `user` announced last against the pins.
    pub(super) fn recheck(&mut self, now: Instant, user: UserId, out: &mut Vec<Action>) {
        let refused = self.refuses(user);
        self.check(now, user, out);
        if refused && !self.refuses(user) {
            self.trusted_after_all(now, out);
        }
    }

    fn check(&mut self, now: Instant, user: UserId, out: &mut Vec<Action>) {
        let me = self.me;
        let Some(j) = self.join.as_mut() else { return };
        let Some(a) = j.announces.get(&user).cloned() else {
            return;
        };
        let checked = trust::check(self.pins.as_ref(), &a);
        let shown = PeerSecurity {
            user,
            trust: checked.trust,
            safety_number: checked.safety_number,
            key: checked.key,
        };
        if j.trust.get(&user) != Some(&shown) {
            j.trust.insert(user, shown.clone());
            out.push(Action::Peer(shown));
        }
        let Some(verified) = checked.peer else {
            // Fail closed: no key goes to or comes from this peer now, and
            // a key it held is rotated away as if it had left.
            j.queue.retain(|q| q.target != user);
            if let Some(peer) = j.peers.remove(&user) {
                retire(j, user, peer.public_key);
                self.derive_role(now, true, out);
            }
            return;
        };
        let replaced = match j.peers.get_mut(&user) {
            Some(peer) if peer.public_key == a.public_key => {
                peer.key_slots = a.key_slots;
                peer.bound_offers |= a.bound_offers;
                None
            }
            Some(peer) => Some(peer.public_key.clone()),
            None => None,
        };
        if let Some(old) = replaced {
            retire(j, user, old);
        }
        if replaced_or_new(j, user, &a) {
            j.peers.insert(
                user,
                Peer {
                    verified,
                    public_key: a.public_key.clone(),
                    key_slots: a.key_slots,
                    bound_offers: a.bound_offers,
                    high_water: None,
                },
            );
        }
        if j.role != KeyRole::Holder {
            return;
        }
        if user < me {
            return self.derive_role(now, false, out);
        }
        let Some(slot) = j.room.as_ref().map(|r| r.placement.slot) else {
            return;
        };
        if !a.key_slots && slot != KeySlot::Zero {
            // An older client only knows slot 0: rotate everyone back to it.
            self.rotate(now, out);
        } else {
            enqueue(j, user, false);
        }
    }
}
