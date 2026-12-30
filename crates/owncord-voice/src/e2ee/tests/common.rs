//! Clients, a peer driven by hand, and what a test reads out of the
//! machine's actions.

use super::*;

pub(super) fn uid(id: i64) -> UserId {
    UserId::new(id).unwrap()
}

pub(super) fn t0() -> Instant {
    Instant::now()
}

pub(super) fn security(me: UserId, identity: &IdentityKey, pins: Arc<dyn PinBook>) -> CallSecurity {
    CallSecurity {
        me,
        identity: IdentitySecret::new(SecretSlice::from(identity.to_pkcs8().unwrap().to_vec())),
        pins,
    }
}

pub(super) struct Client {
    pub(super) m: E2eeMachine,
    pub(super) book: Arc<MemoryPinBook>,
    pub(super) identity: IdentityPublicKey,
}

pub(super) fn client(id: i64) -> Client {
    let identity = IdentityKey::generate().unwrap();
    let book = Arc::new(MemoryPinBook::default());
    let m = E2eeMachine::new(
        &security(uid(id), &identity, book.clone()),
        vec![Arc::from("vp8")],
        SystemKeys,
    )
    .unwrap();
    Client {
        m,
        book,
        identity: identity.public().clone(),
    }
}

/// A peer driven by hand: its own identity and ephemeral key.
pub(super) struct FakePeer {
    id: UserId,
    pub(super) identity: IdentityKey,
    eph: EphemeralKey,
}

impl FakePeer {
    pub(super) fn new(id: i64) -> Self {
        Self {
            id: uid(id),
            identity: IdentityKey::generate().unwrap(),
            eph: EphemeralKey::generate().unwrap(),
        }
    }

    pub(super) fn announce(&self, key_slots: bool, bound_offers: bool) -> PeerAnnounce {
        let sig = self
            .identity
            .sign_announce(self.id, self.eph.public())
            .unwrap();
        PeerAnnounce {
            user: self.id,
            public_key: Arc::from(self.eph.public().to_base64()),
            signature: Arc::from(sig.to_base64()),
            identity_public_key: Some(Arc::from(self.identity.public().to_base64())),
            video_decode: Vec::new(),
            key_slots,
            bound_offers,
        }
    }

    pub(super) fn rekey(&mut self) {
        self.eph = EphemeralKey::generate().unwrap();
    }

    /// The machine as this peer sees it, from the machine's announce.
    pub(super) fn sees(&self, user: UserId, announce: &PeerAnnounce) -> VerifiedPeer {
        let id = IdentityPublicKey::from_base64(announce.identity_public_key.as_deref().unwrap())
            .unwrap();
        verify_announce(
            &id,
            user,
            owncord_crypto::EphemeralPublic::from_base64(&announce.public_key).unwrap(),
            &owncord_crypto::AnnounceSignature::from_base64(&announce.signature).unwrap(),
        )
        .unwrap()
    }

    pub(super) fn offer(
        &self,
        to: UserId,
        to_announce: &PeerAnnounce,
        key: &RoomKey,
        epoch: u64,
        version: OfferVersion,
        placement: Placement,
    ) -> PeerOffer {
        let w = self
            .eph
            .wrap(
                &self.sees(to, to_announce),
                self.id,
                key,
                Epoch::new(epoch).unwrap(),
                version,
                placement,
            )
            .unwrap();
        PeerOffer {
            from: self.id,
            encrypted_key: Arc::from(w.encrypted_key),
            iv: Arc::from(w.iv),
        }
    }

    pub(super) fn open(
        &self,
        from: UserId,
        from_announce: &PeerAnnounce,
        offer: &OutboundSignal,
    ) -> Unwrapped {
        let OutboundSignal::Offer {
            encrypted_key, iv, ..
        } = offer
        else {
            panic!("not an offer");
        };
        self.eph
            .unwrap(
                &self.sees(from, from_announce),
                self.id,
                &WrappedOffer {
                    encrypted_key: encrypted_key.to_string(),
                    iv: iv.to_string(),
                },
                OfferVersion::V1,
            )
            .unwrap()
    }
}

pub(super) fn as_peer_announce(user: UserId, frame: &OutboundSignal) -> PeerAnnounce {
    let OutboundSignal::Announce {
        public_key,
        signature,
        identity_public_key,
        video_decode,
        key_slots,
        bound_offers,
    } = frame
    else {
        panic!("not an announce");
    };
    PeerAnnounce {
        user,
        public_key: public_key.clone(),
        signature: signature.clone(),
        identity_public_key: Some(identity_public_key.clone()),
        video_decode: video_decode.clone(),
        key_slots: *key_slots,
        bound_offers: *bound_offers,
    }
}

pub(super) fn announces(actions: &[Action]) -> Vec<&OutboundSignal> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Send(s @ OutboundSignal::Announce { .. }) => Some(s),
            _ => None,
        })
        .collect()
}

pub(super) fn offers(actions: &[Action]) -> Vec<&OutboundSignal> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Send(s @ OutboundSignal::Offer { .. }) => Some(s),
            _ => None,
        })
        .collect()
}

pub(super) fn offer_targets(actions: &[Action]) -> Vec<UserId> {
    offers(actions)
        .into_iter()
        .filter_map(|o| match o {
            OutboundSignal::Offer { target, .. } => Some(*target),
            _ => None,
        })
        .collect()
}

pub(super) fn set_keys(actions: &[Action]) -> Vec<(KeySlot, Vec<u8>, bool)> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::SetKey {
                slot,
                material,
                send,
            } => Some((*slot, material.expose().to_vec(), *send)),
            _ => None,
        })
        .collect()
}

pub(super) fn trusts(actions: &[Action]) -> Vec<(UserId, PeerTrust, bool)> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Peer(p) => Some((p.user, p.trust, p.safety_number.is_some())),
            _ => None,
        })
        .collect()
}

pub(super) fn gone(actions: &[Action]) -> Vec<UserId> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::PeerGone(user) => Some(*user),
            _ => None,
        })
        .collect()
}

pub(super) fn refused(actions: &[Action]) -> Vec<E2eeFailure> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Refused { why, .. } => Some(*why),
            _ => None,
        })
        .collect()
}

pub(super) fn failed(actions: &[Action]) -> Option<E2eeFailure> {
    actions.iter().find_map(|a| match a {
        Action::Failed(why) => Some(*why),
        _ => None,
    })
}

pub(super) fn material(key: &RoomKey) -> Vec<u8> {
    key.frame_key_material().to_vec()
}

/// A member at id `me` that joined (roster seen), with its own announce.
pub(super) fn joined_member(me: i64, roster: &[i64]) -> (Client, PeerAnnounce) {
    let mut c = client(me);
    let now = t0();
    let out = c.m.handle(
        now,
        Input::JoinStarted {
            role: KeyRole::Member,
        },
    );
    let own = as_peer_announce(uid(me), announces(&out)[0]);
    c.m.handle(now, Input::Roster(roster.iter().map(|i| uid(*i)).collect()));
    (c, own)
}

/// A holder at id `me` that joined (roster seen), with its own announce.
pub(super) fn joined_holder(me: i64, roster: &[i64]) -> (Client, PeerAnnounce) {
    let mut c = client(me);
    let now = t0();
    let out = c.m.handle(
        now,
        Input::JoinStarted {
            role: KeyRole::Holder,
        },
    );
    let own = as_peer_announce(uid(me), announces(&out)[0]);
    c.m.handle(now, Input::Roster(roster.iter().map(|i| uid(*i)).collect()));
    (c, own)
}

pub(super) fn join(c: &Client) -> &Join {
    c.m.join.as_ref().unwrap()
}

pub(super) fn holder_offer(peer: &FakePeer, own: &PeerAnnounce, key: &RoomKey) -> PeerOffer {
    peer.offer(uid(10), own, key, 1, OfferVersion::V3, Placement::LEGACY)
}

/// For whom the client said it waits, in order.
pub(super) fn waits_for(actions: &[Action]) -> Vec<Option<UserId>> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::WaitsFor(user) => Some(*user),
            _ => None,
        })
        .collect()
}
