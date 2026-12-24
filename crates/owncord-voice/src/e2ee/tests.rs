//! Behaviours ported from J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/e2eePeerState.test.ts`, `e2eeOffer.test.ts`,
//! `e2eeEpoch.test.ts`, `e2eeWorker.test.ts` and `e2eeIdentity.test.ts`, plus
//! multi-client scripts and properties.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::Ordering;

use owncord_crypto::{IdentityPublicKey, PinSet, Unwrapped, verify_announce};
use owncord_voice_api::{IdentitySecret, MemoryPinBook, PeerTrust, PinRead, PinWrite};
use proptest::prelude::*;
use secrecy::SecretSlice;

use super::*;

// ── Fixtures ────────────────────────────────────────────────────────────────

fn uid(id: i64) -> UserId {
    UserId::new(id).unwrap()
}

fn t0() -> Instant {
    Instant::now()
}

fn security(me: UserId, identity: &IdentityKey, pins: Arc<dyn PinBook>) -> CallSecurity {
    CallSecurity {
        me,
        identity: IdentitySecret::new(SecretSlice::from(identity.to_pkcs8().unwrap().to_vec())),
        pins,
    }
}

struct Client {
    m: E2eeMachine,
    book: Arc<MemoryPinBook>,
    identity: IdentityPublicKey,
}

fn client(id: i64) -> Client {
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
struct FakePeer {
    id: UserId,
    identity: IdentityKey,
    eph: EphemeralKey,
}

impl FakePeer {
    fn new(id: i64) -> Self {
        Self {
            id: uid(id),
            identity: IdentityKey::generate().unwrap(),
            eph: EphemeralKey::generate().unwrap(),
        }
    }

    fn announce(&self, key_slots: bool, bound_offers: bool) -> PeerAnnounce {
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

    fn rekey(&mut self) {
        self.eph = EphemeralKey::generate().unwrap();
    }

    /// The machine as this peer sees it, from the machine's announce.
    fn sees(&self, user: UserId, announce: &PeerAnnounce) -> VerifiedPeer {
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

    fn offer(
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

    fn open(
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

fn as_peer_announce(user: UserId, frame: &OutboundSignal) -> PeerAnnounce {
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

fn announces(actions: &[Action]) -> Vec<&OutboundSignal> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Send(s @ OutboundSignal::Announce { .. }) => Some(s),
            _ => None,
        })
        .collect()
}

fn offers(actions: &[Action]) -> Vec<&OutboundSignal> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Send(s @ OutboundSignal::Offer { .. }) => Some(s),
            _ => None,
        })
        .collect()
}

fn offer_targets(actions: &[Action]) -> Vec<UserId> {
    offers(actions)
        .into_iter()
        .filter_map(|o| match o {
            OutboundSignal::Offer { target, .. } => Some(*target),
            _ => None,
        })
        .collect()
}

fn set_keys(actions: &[Action]) -> Vec<(KeySlot, Vec<u8>, bool)> {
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

fn trusts(actions: &[Action]) -> Vec<(UserId, PeerTrust, bool)> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Peer(p) => Some((p.user, p.trust, p.safety_number.is_some())),
            _ => None,
        })
        .collect()
}

fn gone(actions: &[Action]) -> Vec<UserId> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::PeerGone(user) => Some(*user),
            _ => None,
        })
        .collect()
}

fn refused(actions: &[Action]) -> Vec<E2eeFailure> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Refused { why, .. } => Some(*why),
            _ => None,
        })
        .collect()
}

fn failed(actions: &[Action]) -> Option<E2eeFailure> {
    actions.iter().find_map(|a| match a {
        Action::Failed(why) => Some(*why),
        _ => None,
    })
}

fn material(key: &RoomKey) -> Vec<u8> {
    key.frame_key_material().to_vec()
}

/// A member at id `me` that joined (roster seen), with its own announce.
fn joined_member(me: i64, roster: &[i64]) -> (Client, PeerAnnounce) {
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
fn joined_holder(me: i64, roster: &[i64]) -> (Client, PeerAnnounce) {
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

fn join(c: &Client) -> &Join {
    c.m.join.as_ref().unwrap()
}

// ── Identity and own announce (e2eeIdentity.test.ts) ────────────────────────

#[test]
fn own_announce_is_signed_and_carries_the_signing_key_and_capabilities() {
    let mut c = client(7);
    let out = c.m.handle(
        t0(),
        Input::JoinStarted {
            role: KeyRole::Member,
        },
    );
    let frame = announces(&out)[0];
    let OutboundSignal::Announce {
        identity_public_key,
        video_decode,
        key_slots,
        bound_offers,
        ..
    } = frame
    else {
        unreachable!()
    };
    assert_eq!(**identity_public_key, *c.identity.to_base64());
    assert_eq!(video_decode, &vec![Arc::<str>::from("vp8")]);
    assert!(*key_slots && *bound_offers);
    // It verifies as user 7's, against the key it carries.
    FakePeer::new(9).sees(uid(7), &as_peer_announce(uid(7), frame));
}

#[test]
fn an_identity_key_that_does_not_parse_is_refused() {
    let sec = CallSecurity {
        me: uid(1),
        identity: IdentitySecret::new(SecretSlice::from(b"not der".to_vec())),
        pins: Arc::new(MemoryPinBook::default()),
    };
    assert_eq!(
        E2eeMachine::new(&sec, Vec::new(), SystemKeys).unwrap_err(),
        E2eeFailure::BadFormat
    );
}

#[test]
fn every_join_attempt_uses_a_new_ephemeral_key_so_a_late_offer_cannot_open() {
    let holder = FakePeer::new(1);
    let mut c = client(2);
    let now = t0();
    let first = c.m.handle(
        now,
        Input::JoinStarted {
            role: KeyRole::Member,
        },
    );
    let first = as_peer_announce(uid(2), announces(&first)[0]);
    c.m.handle(now, Input::Announce(holder.announce(true, true)));
    let late = holder.offer(
        uid(2),
        &first,
        &RoomKey::generate().unwrap(),
        1,
        OfferVersion::V3,
        Placement::LEGACY,
    );
    let second = c.m.handle(
        now,
        Input::JoinStarted {
            role: KeyRole::Member,
        },
    );
    let second = as_peer_announce(uid(2), announces(&second)[0]);
    assert_ne!(first.public_key, second.public_key);
    assert!(second.signature != first.signature);
    c.m.handle(now, Input::Announce(holder.announce(true, true)));
    let out = c.m.handle(now, Input::Offer(late));
    assert!(set_keys(&out).is_empty());
    assert_eq!(refused(&out), vec![E2eeFailure::BadFormat]);
}

#[test]
fn key_material_never_reaches_debug() {
    let (mut c, _) = joined_holder(1, &[1]);
    let out = c.m.handle(t0(), Input::Tick);
    let shown = format!("{:?} {:?}", c.m, out);
    let Some(room) = &join(&c).room else {
        panic!("holder has a key")
    };
    let text = String::from_utf8(material(&room.key)).unwrap();
    assert!(!shown.contains(&text));
    let key = FrameKey(room.key.frame_key_material());
    assert_eq!(format!("{key:?}"), "FrameKey([redacted])");
}

struct NoRandom;

impl KeySource for NoRandom {
    fn ephemeral(&mut self) -> Result<EphemeralKey, CryptoError> {
        Err(CryptoError::Rng)
    }
    fn room_key(&mut self) -> Result<RoomKey, CryptoError> {
        Err(CryptoError::Rng)
    }
}

#[test]
fn a_failed_random_source_fails_the_call_closed() {
    let identity = IdentityKey::generate().unwrap();
    let sec = security(uid(1), &identity, Arc::new(MemoryPinBook::default()));
    let mut m = E2eeMachine::new(&sec, Vec::new(), NoRandom).unwrap();
    let out = m.handle(
        t0(),
        Input::JoinStarted {
            role: KeyRole::Holder,
        },
    );
    assert_eq!(failed(&out), Some(E2eeFailure::NoRoomKey));
    assert!(announces(&out).is_empty());
    assert_eq!(m.role(), None);
}

// ── Announce verification (e2eePeerState.test.ts) ───────────────────────────

#[test]
fn pins_on_first_sight_then_verifies_against_the_pin_without_rewriting() {
    let (mut c, _) = joined_member(2, &[1, 2, 3]);
    let peer = FakePeer::new(3);
    let out = c.m.handle(t0(), Input::Announce(peer.announce(true, true)));
    assert_eq!(trusts(&out), vec![(uid(3), PeerTrust::FirstSight, true)]);
    let PinRead::Pinned(text) = c.book.read(uid(3)) else {
        panic!("pinned")
    };
    assert_eq!(*text, *peer.identity.public().to_base64());

    // Next call: the stored pin verifies; nothing is written.
    let (mut c2, _) = joined_member(2, &[1, 2, 3]);
    assert_eq!(c2.book.write(uid(3), None, text.clone()), PinWrite::Stored);
    let out =
        c2.m.handle(t0(), Input::Announce(peer.announce(true, true)));
    assert_eq!(trusts(&out), vec![(uid(3), PeerTrust::Verified, true)]);
    assert_eq!(c2.book.read(uid(3)), PinRead::Pinned(text));
}

#[test]
fn a_second_device_is_pinned_unacknowledged_and_stays_new_device_until_confirmed() {
    let (mut c, _) = joined_member(2, &[1, 2, 3]);
    let mut peer = FakePeer::new(3);
    c.m.handle(t0(), Input::Announce(peer.announce(true, true)));
    let first = peer.identity.public().clone();
    peer.identity = IdentityKey::generate().unwrap();
    peer.rekey();
    let out = c.m.handle(t0(), Input::Announce(peer.announce(true, true)));
    assert_eq!(trusts(&out), vec![(uid(3), PeerTrust::NewDevice, true)]);
    assert!(join(&c).peers.contains_key(&uid(3)), "keys still exchanged");
    let PinRead::Pinned(text) = c.book.read(uid(3)) else {
        panic!()
    };
    let set = PinSet::decode(&text).unwrap();
    assert!(set.contains(&first) && set.is_unacknowledged(peer.identity.public()));

    // Same key again: no new notice, still amber.
    let out = c.m.handle(t0(), Input::Announce(peer.announce(true, true)));
    assert!(trusts(&out).is_empty());

    // The user confirms it: PinsChanged turns it green.
    let mut set = set;
    set.acknowledge(peer.identity.public());
    c.book.write(uid(3), Some(text), Arc::from(set.encode()));
    let out = c.m.handle(t0(), Input::PinsChanged(uid(3)));
    assert_eq!(trusts(&out), vec![(uid(3), PeerTrust::Verified, true)]);
}

#[test]
fn a_sixth_unseen_key_is_blocked_without_writing_or_evicting() {
    let (mut c, _) = joined_member(2, &[1, 2, 3]);
    let mut set = PinSet::new();
    for _ in 0..5 {
        set.add_verified(IdentityKey::generate().unwrap().public());
    }
    let text: Arc<str> = Arc::from(set.encode());
    c.book.write(uid(3), None, text.clone());
    let peer = FakePeer::new(3);
    let out = c.m.handle(t0(), Input::Announce(peer.announce(true, true)));
    assert_eq!(trusts(&out), vec![(uid(3), PeerTrust::Blocked, true)]);
    assert_eq!(c.book.read(uid(3)), PinRead::Pinned(text.clone()));
    assert!(!join(&c).peers.contains_key(&uid(3)));

    // Confirming the new key (evicting the oldest) unblocks it.
    set.confirm(peer.identity.public());
    c.book.write(uid(3), Some(text), Arc::from(set.encode()));
    let out = c.m.handle(t0(), Input::PinsChanged(uid(3)));
    assert_eq!(trusts(&out), vec![(uid(3), PeerTrust::Verified, true)]);
    assert!(join(&c).peers.contains_key(&uid(3)));
}

#[test]
fn announces_that_do_not_verify_are_unverified_and_pin_nothing() {
    let (mut c, _) = joined_member(2, &[1, 2, 3, 4, 5, 6]);
    let peer = FakePeer::new(3);

    let mut bad_sig = peer.announce(true, true);
    bad_sig.signature = FakePeer::new(3).announce(true, true).signature;
    let mut other_device = peer.announce(true, true);
    other_device.identity_public_key = Some(Arc::from(
        IdentityKey::generate().unwrap().public().to_base64(),
    ));
    let mut no_identity = peer.announce(true, true);
    no_identity.identity_public_key = None;
    let mut garbage = peer.announce(true, true);
    garbage.signature = Arc::from("not base64!");
    let mut wrong_user = peer.announce(true, true);
    wrong_user.user = uid(4);

    for a in [bad_sig, other_device, no_identity, garbage, wrong_user] {
        let user = a.user;
        let out = c.m.handle(t0(), Input::Announce(a));
        assert_eq!(trusts(&out), vec![(user, PeerTrust::Unverified, false)]);
        assert_eq!(c.book.read(user), PinRead::Unpinned);
        assert!(!join(&c).peers.contains_key(&user));
        c.m.handle(t0(), Input::PeerLeft(user));
    }
}

#[test]
fn an_unreadable_or_refusing_pin_store_fails_closed() {
    let (mut c, _) = joined_member(2, &[1, 2, 3]);
    c.book.broken.store(true, Ordering::Relaxed);
    let peer = FakePeer::new(3);
    let out = c.m.handle(t0(), Input::Announce(peer.announce(true, true)));
    assert_eq!(trusts(&out), vec![(uid(3), PeerTrust::StoreFailed, false)]);
    assert!(!join(&c).peers.contains_key(&uid(3)));
}

/// Refuses writes, or answers `Conflict` a set number of times.
#[derive(Debug)]
struct OddBook {
    inner: MemoryPinBook,
    conflicts: std::sync::atomic::AtomicUsize,
    refuse: bool,
}

impl PinBook for OddBook {
    fn read(&self, user: UserId) -> PinRead {
        self.inner.read(user)
    }
    fn write(&self, user: UserId, expected: Option<Arc<str>>, new: Arc<str>) -> PinWrite {
        if self.refuse {
            return PinWrite::Refused;
        }
        if self.conflicts.load(Ordering::Relaxed) > 0 {
            self.conflicts.fetch_sub(1, Ordering::Relaxed);
            return PinWrite::Conflict;
        }
        self.inner.write(user, expected, new)
    }
}

fn odd_member(book: Arc<OddBook>) -> E2eeMachine {
    let identity = IdentityKey::generate().unwrap();
    let mut m =
        E2eeMachine::new(&security(uid(2), &identity, book), Vec::new(), SystemKeys).unwrap();
    m.handle(
        t0(),
        Input::JoinStarted {
            role: KeyRole::Member,
        },
    );
    m
}

#[test]
fn a_refused_pin_write_is_store_failed_and_a_conflict_is_retried() {
    let peer = FakePeer::new(3);
    let book = Arc::new(OddBook {
        inner: MemoryPinBook::default(),
        conflicts: 0.into(),
        refuse: true,
    });
    let mut m = odd_member(book);
    let out = m.handle(t0(), Input::Announce(peer.announce(true, true)));
    assert_eq!(trusts(&out), vec![(uid(3), PeerTrust::StoreFailed, false)]);

    let book = Arc::new(OddBook {
        inner: MemoryPinBook::default(),
        conflicts: 2.into(),
        refuse: false,
    });
    let mut m = odd_member(book.clone());
    let out = m.handle(t0(), Input::Announce(peer.announce(true, true)));
    assert_eq!(trusts(&out), vec![(uid(3), PeerTrust::FirstSight, true)]);

    let book = Arc::new(OddBook {
        inner: MemoryPinBook::default(),
        conflicts: 10.into(),
        refuse: false,
    });
    let mut m = odd_member(book);
    let out = m.handle(t0(), Input::Announce(peer.announce(true, true)));
    assert_eq!(trusts(&out), vec![(uid(3), PeerTrust::StoreFailed, false)]);
}

#[test]
fn a_previously_verified_peer_whose_announce_now_fails_gets_no_key() {
    let (mut c, own) = joined_member(2, &[1, 2]);
    let holder = FakePeer::new(1);
    c.m.handle(t0(), Input::Announce(holder.announce(true, true)));
    let mut forged = holder.announce(true, true);
    forged.signature = FakePeer::new(1).announce(true, true).signature;
    c.m.handle(t0(), Input::Announce(forged));
    let key = RoomKey::generate().unwrap();
    let offer = holder.offer(uid(2), &own, &key, 1, OfferVersion::V3, Placement::LEGACY);
    let out = c.m.handle(t0(), Input::Offer(offer));
    assert!(set_keys(&out).is_empty());
    assert_eq!(refused(&out), vec![E2eeFailure::UnpinnedKey]);
}

#[test]
fn a_replayed_retired_key_is_ignored() {
    let (mut c, _) = joined_member(2, &[1, 2, 3]);
    let mut peer = FakePeer::new(3);
    let old = peer.announce(true, true);
    c.m.handle(t0(), Input::Announce(old.clone()));
    peer.rekey();
    let new = peer.announce(true, true);
    c.m.handle(t0(), Input::Announce(new.clone()));
    let out = c.m.handle(t0(), Input::Announce(old));
    assert!(out.is_empty());
    assert_eq!(join(&c).peers[&uid(3)].public_key, new.public_key);

    // A leave retires the live key too; a rejoin brings a new one.
    c.m.handle(t0(), Input::PeerLeft(uid(3)));
    c.m.handle(t0(), Input::PeerJoined(uid(3)));
    c.m.handle(t0(), Input::Announce(new));
    assert!(!join(&c).peers.contains_key(&uid(3)));
    peer.rekey();
    c.m.handle(t0(), Input::Announce(peer.announce(true, true)));
    assert!(join(&c).peers.contains_key(&uid(3)));
}

#[test]
fn a_rejoin_without_a_leave_keeps_the_old_key_until_it_announces() {
    let (mut c, _) = joined_holder(1, &[1, 3]);
    let peer = FakePeer::new(3);
    c.m.handle(t0(), Input::Announce(peer.announce(true, true)));
    let out = c.m.handle(t0(), Input::PeerJoined(uid(3)));
    assert!(join(&c).peers.contains_key(&uid(3)));
    assert!(set_keys(&out).is_empty(), "no rotation");
    let out = c.m.handle(t0(), Input::Roster(vec![uid(1), uid(3)]));
    assert!(out.is_empty());
    assert!(join(&c).peers.contains_key(&uid(3)));
}

// ── Offers received (e2eeOffer.test.ts) ─────────────────────────────────────

#[test]
fn applies_an_offer_records_its_epoch_and_secures_the_join() {
    let (mut c, own) = joined_member(2, &[1, 2]);
    let holder = FakePeer::new(1);
    c.m.handle(t0(), Input::Announce(holder.announce(true, true)));
    let key = RoomKey::generate().unwrap();
    let offer = holder.offer(uid(2), &own, &key, 4, OfferVersion::V3, Placement::LEGACY);
    let out = c.m.handle(t0(), Input::Offer(offer));
    assert_eq!(set_keys(&out), vec![(KeySlot::Zero, material(&key), true)]);
    assert!(out.iter().any(|a| matches!(a, Action::Secured)));
    assert_eq!(join(&c).peers[&uid(1)].high_water, Epoch::new(4));
    assert!(join(&c).wait.is_none());
}

#[test]
fn a_first_key_is_used_at_once_then_later_keys_are_staged() {
    let (mut c, own) = joined_member(2, &[1, 2]);
    let holder = FakePeer::new(1);
    c.m.handle(t0(), Input::Announce(holder.announce(true, true)));
    let staged = Placement {
        slot: KeySlot::One,
        stage: true,
    };
    let k1 = RoomKey::generate().unwrap();
    let out = c.m.handle(
        t0(),
        Input::Offer(holder.offer(uid(2), &own, &k1, 1, OfferVersion::V3, staged)),
    );
    assert_eq!(set_keys(&out), vec![(KeySlot::One, material(&k1), true)]);
    let k2 = RoomKey::generate().unwrap();
    let placement = Placement {
        slot: KeySlot::Zero,
        stage: true,
    };
    let now = t0();
    let out = c.m.handle(
        now,
        Input::Offer(holder.offer(uid(2), &own, &k2, 2, OfferVersion::V3, placement)),
    );
    assert_eq!(set_keys(&out), vec![(KeySlot::Zero, material(&k2), false)]);
    assert_eq!(c.m.next_deadline(), Some(now + KEY_SWITCH_DELAY));
}

#[test]
fn a_holder_ignores_offers_from_higher_ids_and_stands_down_for_a_lower_one() {
    let (mut c, own) = joined_holder(5, &[5, 7]);
    let higher = FakePeer::new(7);
    c.m.handle(t0(), Input::Announce(higher.announce(true, true)));
    let key = RoomKey::generate().unwrap();
    let out = c.m.handle(
        t0(),
        Input::Offer(higher.offer(uid(5), &own, &key, 9, OfferVersion::V3, Placement::LEGACY)),
    );
    assert!(set_keys(&out).is_empty() && refused(&out).is_empty());
    assert_eq!(c.m.role(), Some(KeyRole::Holder));

    let lower = FakePeer::new(3);
    c.m.handle(t0(), Input::Announce(lower.announce(true, true)));
    assert_eq!(
        c.m.role(),
        Some(KeyRole::Member),
        "announce from a lower id"
    );
    let out = c.m.handle(
        t0(),
        Input::Offer(lower.offer(uid(5), &own, &key, 1, OfferVersion::V3, Placement::LEGACY)),
    );
    assert_eq!(set_keys(&out).len(), 1);
    assert!(join(&c).rotation_due.is_none());
}

#[test]
fn an_offer_below_the_senders_high_water_mark_is_refused_and_equal_is_fine() {
    let (mut c, own) = joined_member(2, &[1, 2]);
    let mut holder = FakePeer::new(1);
    c.m.handle(t0(), Input::Announce(holder.announce(true, true)));
    let key = RoomKey::generate().unwrap();
    let at = |h: &FakePeer, e| h.offer(uid(2), &own, &key, e, OfferVersion::V3, Placement::LEGACY);
    assert_eq!(
        set_keys(&c.m.handle(t0(), Input::Offer(at(&holder, 5)))).len(),
        1
    );
    assert_eq!(
        set_keys(&c.m.handle(t0(), Input::Offer(at(&holder, 5)))).len(),
        1
    );
    let out = c.m.handle(t0(), Input::Offer(at(&holder, 4)));
    assert!(set_keys(&out).is_empty());
    assert_eq!(refused(&out), vec![E2eeFailure::EpochRollback]);
    // The mark resets when the sender announces a new ephemeral key.
    holder.rekey();
    c.m.handle(t0(), Input::Announce(holder.announce(true, true)));
    assert_eq!(
        set_keys(&c.m.handle(t0(), Input::Offer(at(&holder, 1)))).len(),
        1
    );
}

#[test]
fn a_peer_that_announced_bound_offers_must_send_v3() {
    let (mut c, own) = joined_member(2, &[1, 2]);
    let mut holder = FakePeer::new(1);
    c.m.handle(t0(), Input::Announce(holder.announce(true, true)));
    let key = RoomKey::generate().unwrap();
    let out = c.m.handle(
        t0(),
        Input::Offer(holder.offer(uid(2), &own, &key, 1, OfferVersion::V3, Placement::LEGACY)),
    );
    assert_eq!(set_keys(&out).len(), 1);
    for v in [OfferVersion::V1, OfferVersion::V2] {
        let out = c.m.handle(
            t0(),
            Input::Offer(holder.offer(uid(2), &own, &key, 2, v, Placement::LEGACY)),
        );
        assert!(set_keys(&out).is_empty(), "{v:?}");
        assert_eq!(refused(&out), vec![E2eeFailure::BadFormat]);
    }
    // An older holder that did not announce it may send v1; it joins anew,
    // with its own key.
    holder.rekey();
    c.m.handle(t0(), Input::Announce(holder.announce(false, false)));
    let out = c.m.handle(
        t0(),
        Input::Offer(holder.offer(uid(2), &own, &key, 3, OfferVersion::V1, Placement::LEGACY)),
    );
    assert_eq!(set_keys(&out).len(), 1);
}

#[test]
fn an_offer_from_a_peer_without_a_verified_key_is_refused() {
    let (mut c, own) = joined_member(2, &[1, 2]);
    let holder = FakePeer::new(1);
    let key = RoomKey::generate().unwrap();
    let out = c.m.handle(
        t0(),
        Input::Offer(holder.offer(uid(2), &own, &key, 1, OfferVersion::V3, Placement::LEGACY)),
    );
    assert_eq!(refused(&out), vec![E2eeFailure::UnpinnedKey]);
    assert!(set_keys(&out).is_empty());
}

// ── Waiting for the first key (e2eeSetup.ts awaitHolderOffer) ───────────────

#[test]
fn a_member_announces_again_after_ten_seconds_and_fails_five_seconds_later() {
    let mut c = client(2);
    let now = t0();
    c.m.handle(
        now,
        Input::JoinStarted {
            role: KeyRole::Member,
        },
    );
    assert_eq!(c.m.next_deadline(), Some(now + FIRST_OFFER_WAIT));
    let out = c.m.handle(
        now + FIRST_OFFER_WAIT - Duration::from_millis(1),
        Input::Tick,
    );
    assert!(out.is_empty());
    let later = now + FIRST_OFFER_WAIT;
    let out = c.m.handle(later, Input::Tick);
    assert_eq!(announces(&out).len(), 1);
    let out = c.m.handle(later + RETRY_OFFER_WAIT, Input::Tick);
    assert_eq!(failed(&out), Some(E2eeFailure::NoRoomKey));
    assert!(matches!(out[0], Action::ClearKeys));
    assert!(c.m.handle(later + RETRY_OFFER_WAIT, Input::Tick).is_empty());
}

#[test]
fn a_bad_offer_while_waiting_announces_again_at_once() {
    let (mut c, own) = joined_member(2, &[1, 2]);
    let holder = FakePeer::new(1);
    c.m.handle(t0(), Input::Announce(holder.announce(true, true)));
    let mut offer = holder.offer(
        uid(2),
        &own,
        &RoomKey::generate().unwrap(),
        1,
        OfferVersion::V3,
        Placement::LEGACY,
    );
    offer.iv = Arc::from("AAAAAAAAAAAAAAAA");
    let now = t0();
    let out = c.m.handle(now, Input::Offer(offer.clone()));
    assert_eq!(announces(&out).len(), 1);
    assert_eq!(c.m.next_deadline(), Some(now + RETRY_OFFER_WAIT));
    let out = c.m.handle(now, Input::Offer(offer));
    assert_eq!(failed(&out), Some(E2eeFailure::NoRoomKey));
}

#[test]
fn junk_offers_from_a_non_holder_leave_the_wait_alone() {
    let (mut c, own) = joined_member(5, &[1, 3, 5]);
    let holder = FakePeer::new(1);
    let other = FakePeer::new(3);
    for p in [&holder, &other] {
        c.m.handle(t0(), Input::Announce(p.announce(true, true)));
    }
    let deadline = c.m.next_deadline();
    let mut junk = other.offer(
        uid(5),
        &own,
        &RoomKey::generate().unwrap(),
        1,
        OfferVersion::V3,
        Placement::LEGACY,
    );
    junk.iv = Arc::from("AAAAAAAAAAAAAAAA");
    for _ in 0..5 {
        let out = c.m.handle(t0(), Input::Offer(junk.clone()));
        assert_eq!(refused(&out), vec![E2eeFailure::BadFormat]);
        assert!(announces(&out).is_empty() && failed(&out).is_none());
    }
    assert_eq!(c.m.next_deadline(), deadline);
    let key = RoomKey::generate().unwrap();
    let out = c.m.handle(
        t0(),
        Input::Offer(holder.offer(uid(5), &own, &key, 1, OfferVersion::V3, Placement::LEGACY)),
    );
    assert_eq!(set_keys(&out), vec![(KeySlot::Zero, material(&key), true)]);
    assert!(c.m.is_secured());
}

/// A lower id that is only listed (away for the moment) hands out no key:
/// the holder goes on until that member's announce verified.
#[test]
fn a_holder_goes_on_while_a_lower_id_is_only_listed() {
    let (mut c, _) = joined_holder(5, &[3, 5, 7]);
    assert_eq!(c.m.role(), Some(KeyRole::Holder));
    let peer = FakePeer::new(7);
    let out = c.m.handle(t0(), Input::Announce(peer.announce(true, true)));
    let out: Vec<Action> = out
        .into_iter()
        .chain(c.m.handle(t0(), Input::Tick))
        .collect();
    assert_eq!(offer_targets(&out), vec![uid(7)]);
    // The peer leaves again: still this client's rotation.
    let out = c.m.handle(t0(), Input::PeerLeft(uid(7)));
    assert_eq!(set_keys(&out).len(), 1);

    let mut forged = FakePeer::new(3).announce(true, true);
    forged.signature = FakePeer::new(3).announce(true, true).signature;
    c.m.handle(t0(), Input::Announce(forged));
    assert_eq!(c.m.role(), Some(KeyRole::Holder));
    let back = FakePeer::new(3);
    c.m.handle(t0(), Input::Announce(back.announce(true, true)));
    assert_eq!(c.m.role(), Some(KeyRole::Member));
}

#[test]
fn a_member_elected_while_waiting_makes_the_key_itself() {
    let (mut c, _) = joined_member(2, &[1, 2, 3]);
    let peer = FakePeer::new(3);
    c.m.handle(t0(), Input::Announce(peer.announce(true, true)));
    let out = c.m.handle(t0(), Input::PeerLeft(uid(1)));
    assert_eq!(c.m.role(), Some(KeyRole::Holder));
    assert!(out.iter().any(|a| matches!(a, Action::Secured)));
    assert_eq!(offer_targets(&out), vec![uid(3)]);
    assert!(join(&c).wait.is_none());
}

#[test]
fn announces_outside_a_join_attempt_carry_over_to_none() {
    let mut c = client(5);
    let lower = FakePeer::new(3);
    assert!(
        c.m.handle(t0(), Input::Announce(lower.announce(true, true)))
            .is_empty()
    );
    let out = c.m.handle(
        t0(),
        Input::JoinStarted {
            role: KeyRole::Holder,
        },
    );
    assert!(offers(&out).is_empty());
    assert_eq!(c.m.role(), Some(KeyRole::Holder));
    assert!(join(&c).peers.is_empty() && join(&c).announces.is_empty());

    c.m.handle(t0(), Input::Ended);
    assert!(
        c.m.handle(t0(), Input::Announce(lower.announce(true, true)))
            .is_empty()
    );
    c.m.handle(
        t0(),
        Input::JoinStarted {
            role: KeyRole::Holder,
        },
    );
    assert_eq!(c.m.role(), Some(KeyRole::Holder));
    assert!(join(&c).peers.is_empty());
}

#[test]
fn a_keyed_peer_dropped_for_trust_is_rotated_away_like_a_leave() {
    let (mut c, _) = joined_holder(1, &[1, 2, 3]);
    let p2 = FakePeer::new(2);
    let p3 = FakePeer::new(3);
    for p in [&p2, &p3] {
        c.m.handle(t0(), Input::Announce(p.announce(true, true)));
    }
    let epoch = join(&c).epoch;

    // The user's pin edit leaves 3 with five other keys: blocked.
    let mut full = PinSet::new();
    for _ in 0..5 {
        full.add_verified(IdentityKey::generate().unwrap().public());
    }
    let PinRead::Pinned(old) = c.book.read(uid(3)) else {
        panic!()
    };
    c.book.write(uid(3), Some(old), Arc::from(full.encode()));
    let out = c.m.handle(t0(), Input::PinsChanged(uid(3)));
    assert_eq!(trusts(&out), vec![(uid(3), PeerTrust::Blocked, true)]);
    assert_eq!(set_keys(&out).len(), 1, "rotated at once");
    assert_eq!(offer_targets(&out), vec![uid(2)]);
    assert!(join(&c).epoch > epoch);
    let key3 = p3.announce(true, true).public_key;
    assert!(
        join(&c)
            .retired
            .iter()
            .any(|(u, k)| *u == uid(3) && *k == key3)
    );

    // Its leave later needs no second rotation.
    let out = c.m.handle(t0(), Input::PeerLeft(uid(3)));
    assert!(set_keys(&out).is_empty());

    // A pin store that stops working drops 2 the same way.
    c.book.broken.store(true, Ordering::Relaxed);
    let out =
        c.m.handle(t0() + KEY_SWITCH_DELAY, Input::PinsChanged(uid(2)));
    assert_eq!(trusts(&out), vec![(uid(2), PeerTrust::StoreFailed, false)]);
    assert_eq!(set_keys(&out).len(), 1);
    assert!(offer_targets(&out).is_empty());
}

#[test]
fn a_member_dropping_a_keyed_peer_does_not_make_keys() {
    let (mut c, _) = joined_member(5, &[1, 5, 7]);
    let p7 = FakePeer::new(7);
    c.m.handle(t0(), Input::Announce(p7.announce(true, true)));
    let mut forged = p7.announce(true, true);
    forged.signature = FakePeer::new(7).announce(true, true).signature;
    let out = c.m.handle(t0(), Input::Announce(forged));
    assert!(set_keys(&out).is_empty());
    assert_eq!(c.m.role(), Some(KeyRole::Member));
    assert!(!join(&c).peers.contains_key(&uid(7)));
}

#[test]
fn an_announce_before_its_senders_state_does_not_make_the_holder_flap() {
    let (mut c, _) = joined_holder(5, &[5, 7, 9]);
    for id in [7, 9] {
        c.m.handle(
            t0(),
            Input::Announce(FakePeer::new(id).announce(true, true)),
        );
    }
    let lower = FakePeer::new(3);
    c.m.handle(t0(), Input::Announce(lower.announce(true, true)));
    assert_eq!(c.m.role(), Some(KeyRole::Member));
    // A higher id's state arrives before the lower one's.
    let out = c.m.handle(t0(), Input::PeerJoined(uid(11)));
    assert!(set_keys(&out).is_empty() && offers(&out).is_empty());
    assert_eq!(c.m.role(), Some(KeyRole::Member));
    let out = c.m.handle(t0(), Input::PeerJoined(uid(3)));
    assert!(set_keys(&out).is_empty());
    assert_eq!(c.m.role(), Some(KeyRole::Member));
    // Only its leave hands the key back.
    let out = c.m.handle(t0(), Input::PeerLeft(uid(3)));
    assert_eq!(c.m.role(), Some(KeyRole::Holder));
    assert_eq!(set_keys(&out).len(), 1);
    assert_eq!(offer_targets(&out), vec![uid(7), uid(9)]);
}

#[test]
fn a_snapshot_drops_announcers_and_keyed_peers_not_in_it() {
    let (mut c, _) = joined_holder(1, &[1, 2]);
    for id in [2, 3] {
        c.m.handle(
            t0(),
            Input::Announce(FakePeer::new(id).announce(true, true)),
        );
    }
    let mut no_key = FakePeer::new(4).announce(true, true);
    no_key.identity_public_key = None;
    c.m.handle(t0(), Input::Announce(no_key));
    assert_eq!(join(&c).announces.len(), 3);
    let out = c.m.handle(t0(), Input::Roster(vec![uid(1), uid(2)]));
    assert_eq!(gone(&out), vec![uid(3), uid(4)], "whatever they stood for");
    assert_eq!(set_keys(&out).len(), 1, "3 held the key");
    assert_eq!(offer_targets(&out), vec![uid(2)]);
    let j = join(&c);
    assert_eq!(j.peers.keys().copied().collect::<Vec<_>>(), vec![uid(2)]);
    assert_eq!(
        j.announces.keys().copied().collect::<Vec<_>>(),
        vec![uid(2)]
    );
    assert!(!j.trust.contains_key(&uid(4)));
}

// ── Offers sent (e2eeOffer.test.ts sending, e2eeAnnounce.ts) ────────────────

#[test]
fn the_holder_wraps_each_peer_its_own_layout() {
    let (mut c, own) = joined_holder(1, &[1, 2, 3, 4]);
    let v1 = FakePeer::new(2);
    let v2 = FakePeer::new(3);
    let v3 = FakePeer::new(4);
    for (p, slots, bound) in [(&v1, false, false), (&v2, true, false), (&v3, true, true)] {
        let out = c.m.handle(t0(), Input::Announce(p.announce(slots, bound)));
        let o = offers(&out);
        assert_eq!(o.len(), 1);
        let got = p.open(uid(1), &own, o[0]);
        assert_eq!(got.version, OfferVersion::for_peer(slots, bound));
        assert_eq!(got.epoch, Epoch::new(1).unwrap());
        assert_eq!(got.placement, Placement::LEGACY);
    }
}

#[test]
fn a_duplicate_announce_gets_the_current_key_again() {
    let (mut c, _) = joined_holder(1, &[1, 2]);
    let p = FakePeer::new(2);
    assert_eq!(
        offers(&c.m.handle(t0(), Input::Announce(p.announce(true, true)))).len(),
        1
    );
    assert_eq!(
        offers(&c.m.handle(t0(), Input::Announce(p.announce(true, true)))).len(),
        1
    );
}

#[test]
fn offers_are_paced_under_the_servers_limit_from_one_shared_budget() {
    let ids: Vec<i64> = (1..=150).collect();
    let (mut c, _) = joined_holder(1, &ids);
    let mut now = t0();
    let mut sent = 0;
    for id in 2..=150 {
        let out =
            c.m.handle(now, Input::Announce(FakePeer::new(id).announce(true, true)));
        sent += offers(&out).len();
    }
    assert_eq!(sent, OFFER_BUDGET);
    let due = c.m.next_deadline().unwrap();
    assert!(due <= now + OFFER_WINDOW);
    let out = c.m.handle(due - Duration::from_millis(1), Input::Tick);
    assert!(offers(&out).is_empty());
    while sent < 149 {
        now = c.m.next_deadline().unwrap();
        let out = c.m.handle(now, Input::Tick);
        assert!(offers(&out).len() <= OFFER_BUDGET);
        sent += offers(&out).len();
    }
    assert!(join(&c).queue.is_empty());
}

#[test]
fn only_somebody_the_roster_shows_is_offered_a_key() {
    let (mut c, _) = joined_holder(1, &[1, 2]);
    // Announced, not listed (yet): the ones listed don't wait for it.
    let out =
        c.m.handle(t0(), Input::Announce(FakePeer::new(3).announce(true, true)));
    assert!(offers(&out).is_empty());
    let out =
        c.m.handle(t0(), Input::Announce(FakePeer::new(2).announce(true, true)));
    assert_eq!(offer_targets(&out), vec![uid(2)]);
    // Nor on a resume.
    let out = c.m.handle(t0(), Input::Resumed);
    assert_eq!(offer_targets(&out), vec![uid(2)]);
    let out = c.m.handle(t0(), Input::PeerJoined(uid(3)));
    assert_eq!(offer_targets(&out), vec![uid(3)]);
}

#[test]
fn a_queued_offer_for_a_replaced_key_is_never_sent() {
    let ids: Vec<i64> = (1..=70).collect();
    let (mut c, _) = joined_holder(1, &ids);
    let now = t0();
    for id in 2..=70 {
        c.m.handle(now, Input::Announce(FakePeer::new(id).announce(true, true)));
    }
    assert_eq!(join(&c).queue.len(), 69 - OFFER_BUDGET);
    // A keyed peer leaves: the rotation replaces the queue with the new key.
    c.m.handle(now, Input::PeerLeft(uid(2)));
    let serial = join(&c).serial;
    assert!(join(&c).queue.iter().all(|q| q.serial == serial));
    assert_eq!(join(&c).queue.len(), 68);
}

// ── Rotation (e2eeEpoch.test.ts, e2eeLeave.ts) ──────────────────────────────

#[test]
fn the_holder_rotates_every_five_minutes_and_a_member_never_does() {
    let (mut c, own) = joined_holder(1, &[1, 2]);
    let p = FakePeer::new(2);
    c.m.handle(t0(), Input::Announce(p.announce(true, true)));
    let start = join(&c).rotation_due.unwrap();
    let out = c.m.handle(start - Duration::from_millis(1), Input::Tick);
    assert!(set_keys(&out).is_empty());
    let out = c.m.handle(start, Input::Tick);
    assert_eq!(set_keys(&out).len(), 1);
    let got = p.open(uid(1), &own, offers(&out)[0]);
    assert_eq!(got.epoch, Epoch::new(2).unwrap());
    assert_eq!(
        got.placement,
        Placement {
            slot: KeySlot::One,
            stage: true
        }
    );
    assert_eq!(join(&c).rotation_due, Some(start + ROTATION_INTERVAL));

    let (m, _) = joined_member(2, &[1, 2]);
    assert!(join(&m).rotation_due.is_none());
}

#[test]
fn a_keyed_peer_leaving_rotates_and_an_unkeyed_one_does_not() {
    let (mut c, _) = joined_holder(1, &[1, 2, 3, 4]);
    for id in [2, 3] {
        c.m.handle(
            t0(),
            Input::Announce(FakePeer::new(id).announce(true, true)),
        );
    }
    let out = c.m.handle(t0(), Input::PeerLeft(uid(4)));
    assert!(set_keys(&out).is_empty());
    let out = c.m.handle(t0(), Input::PeerLeft(uid(2)));
    assert_eq!(set_keys(&out).len(), 1);
    assert_eq!(offer_targets(&out), vec![uid(3)]);
    assert_eq!(join(&c).epoch, Epoch::new(2).unwrap());
}

#[test]
fn an_older_client_joining_on_slot_one_moves_everyone_back_to_slot_zero() {
    let (mut c, own) = joined_holder(1, &[1, 2, 3]);
    let modern = FakePeer::new(2);
    c.m.handle(t0(), Input::Announce(modern.announce(true, true)));
    let due = join(&c).rotation_due.unwrap();
    c.m.handle(due, Input::Tick);
    c.m.handle(due + KEY_SWITCH_DELAY, Input::Tick);
    assert_eq!(join(&c).slots.send_slot(), KeySlot::One);
    let old = FakePeer::new(3);
    let out = c.m.handle(
        due + KEY_SWITCH_DELAY,
        Input::Announce(old.announce(false, false)),
    );
    assert_eq!(set_keys(&out)[0].0, KeySlot::Zero);
    assert!(set_keys(&out)[0].2, "used at once");
    let mut by_target = BTreeMap::new();
    for o in offers(&out) {
        if let OutboundSignal::Offer { target, .. } = o {
            by_target.insert(*target, o);
        }
    }
    assert_eq!(
        old.open(uid(1), &own, by_target[&uid(3)]).placement,
        Placement::LEGACY
    );
    assert_eq!(
        modern.open(uid(1), &own, by_target[&uid(2)]).placement,
        Placement::LEGACY
    );
}

#[test]
fn leaves_close_together_make_one_rotation_that_serves_the_waiting_first() {
    let ids: Vec<i64> = (1..=70).collect();
    let (mut c, _) = joined_holder(1, &ids);
    let now = t0();
    for id in 2..=70 {
        c.m.handle(now, Input::Announce(FakePeer::new(id).announce(true, true)));
    }
    let out = c.m.handle(now, Input::PeerLeft(uid(2)));
    assert_eq!(set_keys(&out).len(), 1, "the first at once");
    let waiting: Vec<UserId> = join(&c)
        .queue
        .iter()
        .map(|q| q.target)
        .filter(|u| *u != uid(3) && *u != uid(4))
        .collect();
    let epoch = join(&c).epoch;
    for id in [3, 4] {
        let out = c.m.handle(now, Input::PeerLeft(uid(id)));
        assert!(set_keys(&out).is_empty());
    }
    assert_eq!(join(&c).epoch, epoch);
    assert_eq!(join(&c).rotation_due, Some(now + KEY_SWITCH_DELAY));
    let out = c.m.handle(now + KEY_SWITCH_DELAY, Input::Tick);
    assert_eq!(set_keys(&out).len(), 1);
    assert_eq!(join(&c).epoch, epoch.next().unwrap());
    assert_eq!(offer_targets(&out), waiting[..OFFER_BUDGET]);
    assert_eq!(
        waiting[..9],
        (62..=70).map(uid).collect::<Vec<_>>()[..],
        "those the last key never reached"
    );
    assert_eq!(
        join(&c).rotation_due,
        Some(now + KEY_SWITCH_DELAY + ROTATION_INTERVAL)
    );
}

#[test]
fn announced_keys_are_compared_decoded() {
    let (mut c, _) = joined_member(2, &[1, 2, 3]);
    let mut peer = FakePeer::new(3);
    let unpadded = |a: &PeerAnnounce| PeerAnnounce {
        public_key: Arc::from(a.public_key.trim_end_matches('=')),
        ..a.clone()
    };
    let old = peer.announce(true, true);
    assert_ne!(unpadded(&old).public_key, old.public_key);
    c.m.handle(t0(), Input::Announce(old.clone()));
    c.m.handle(t0(), Input::Announce(unpadded(&old)));
    assert_eq!(join(&c).peers[&uid(3)].public_key, old.public_key);
    assert!(join(&c).retired.is_empty(), "not a new key");

    peer.rekey();
    let new = peer.announce(true, true);
    c.m.handle(t0(), Input::Announce(new.clone()));
    let out = c.m.handle(t0(), Input::Announce(unpadded(&old)));
    assert!(out.is_empty(), "the retired key stays retired");
    assert_eq!(join(&c).peers[&uid(3)].public_key, new.public_key);
}

#[test]
fn offers_are_checked_against_this_joins_keys() {
    let (mut c, own) = joined_holder(2, &[1, 2, 3]);
    let third = FakePeer::new(3);
    let out =
        c.m.handle(t0(), Input::Announce(third.announce(true, true)));
    let made = third.open(uid(2), &own, offers(&out)[0]).room_key;
    let lower = FakePeer::new(1);
    c.m.handle(t0(), Input::Announce(lower.announce(true, false)));
    assert_eq!(c.m.role(), Some(KeyRole::Member));
    let out = c.m.handle(
        t0(),
        Input::Offer(lower.offer(uid(2), &own, &made, 9, OfferVersion::V2, Placement::LEGACY)),
    );
    assert_eq!(refused(&out), vec![E2eeFailure::EpochRollback]);
    assert!(set_keys(&out).is_empty());
}

#[test]
fn bound_offers_is_kept_for_a_key() {
    let (mut c, _) = joined_member(2, &[1, 2]);
    let peer = FakePeer::new(1);
    c.m.handle(t0(), Input::Announce(peer.announce(true, true)));
    c.m.handle(t0(), Input::Announce(peer.announce(true, false)));
    assert!(join(&c).peers[&uid(1)].bound_offers);
}

#[test]
fn a_member_asks_again_when_a_new_key_does_not_come() {
    let (mut c, own) = joined_member(2, &[1, 2, 3, 4]);
    let holder = FakePeer::new(1);
    let third = FakePeer::new(3);
    let fourth = FakePeer::new(4);
    for p in [&holder, &third, &fourth] {
        c.m.handle(t0(), Input::Announce(p.announce(true, true)));
    }
    let now = t0();
    let key = RoomKey::generate().unwrap();
    let offer = |epoch, key: &RoomKey| {
        Input::Offer(holder.offer(
            uid(2),
            &own,
            key,
            epoch,
            OfferVersion::V3,
            Placement::LEGACY,
        ))
    };
    c.m.handle(now, offer(1, &key));
    c.m.handle(now, Input::PeerLeft(uid(3)));
    c.m.handle(now + RESUME_CONFIRM_WAIT / 2, Input::PeerLeft(uid(4)));
    let out = c.m.handle(now + RESUME_CONFIRM_WAIT, Input::Tick);
    assert_eq!(announces(&out).len(), 1, "no key after a leave");

    let now = now + RESUME_CONFIRM_WAIT;
    c.m.handle(now, offer(1, &key));
    let out = c.m.handle(now + KEY_STALE_AFTER, Input::Tick);
    assert_eq!(announces(&out).len(), 1, "no periodic key");
    assert_eq!(c.m.next_deadline(), Some(now + KEY_STALE_AFTER * 2));
    let later = now + KEY_STALE_AFTER + RESUME_CONFIRM_WAIT;
    c.m.handle(later, offer(2, &RoomKey::generate().unwrap()));
    let out = c.m.handle(now + KEY_STALE_AFTER * 2, Input::Tick);
    assert!(announces(&out).is_empty(), "the new key restarts the wait");
}

/// The person who left still has the old key, so it is not sent with for
/// longer than the two waits.
#[test]
fn a_member_without_a_new_key_after_a_leave_stops_sending() {
    let unsecured = |out: &[Action]| out.iter().any(|a| matches!(a, Action::Unsecured));
    let secured = |out: &[Action]| out.iter().any(|a| matches!(a, Action::Secured));
    let (mut c, own) = joined_member(2, &[1, 2, 3]);
    let holder = FakePeer::new(1);
    for p in [&holder, &FakePeer::new(3)] {
        c.m.handle(t0(), Input::Announce(p.announce(true, true)));
    }
    let offer = |epoch, slot, stage| {
        let key = RoomKey::generate().unwrap();
        let placement = Placement { slot, stage };
        Input::Offer(holder.offer(uid(2), &own, &key, epoch, OfferVersion::V3, placement))
    };
    let mut now = t0();
    c.m.handle(now, offer(1, KeySlot::Zero, false));
    c.m.handle(now, Input::PeerLeft(uid(3)));
    now += RESUME_CONFIRM_WAIT;
    let out = c.m.handle(now, Input::Tick);
    assert!(announces(&out).len() == 1 && !unsecured(&out));
    now += RETRY_OFFER_WAIT;
    let out = c.m.handle(now, Input::Tick);
    assert!(announces(&out).len() == 1 && unsecured(&out));
    assert!(!c.m.is_secured());
    // It goes on asking, and says so once. A resume changes nothing.
    now += FIRST_OFFER_WAIT;
    let out = c.m.handle(now, Input::Tick);
    assert!(announces(&out).len() == 1 && !unsecured(&out));
    c.m.handle(now, Input::Resumed);
    assert!(!c.m.is_secured());

    // The new key is sent with at once, not after the old one.
    let out = c.m.handle(now, offer(2, KeySlot::One, true));
    assert!(secured(&out));
    assert!(matches!(set_keys(&out)[..], [(KeySlot::One, _, true)]));
    let out = c.m.handle(now + FIRST_OFFER_WAIT, Input::Tick);
    assert!(announces(&out).is_empty() && !unsecured(&out));
}

/// However often this client resumes, and whoever leaves next: it asks 5 s
/// after the first leave and stops sending 5 s later.
#[test]
fn a_resume_does_not_restart_the_wait_after_a_leave() {
    let (mut c, own) = joined_member(2, &[1, 2, 3, 4]);
    let holder = FakePeer::new(1);
    for p in [&holder, &FakePeer::new(3), &FakePeer::new(4)] {
        c.m.handle(t0(), Input::Announce(p.announce(true, true)));
    }
    let key = RoomKey::generate().unwrap();
    let offer = holder.offer(uid(2), &own, &key, 1, OfferVersion::V3, Placement::LEGACY);
    c.m.handle(t0(), Input::Offer(offer));
    c.m.handle(t0(), Input::PeerLeft(uid(3)));
    let second = Duration::from_secs(1);
    let stopped = (RESUME_CONFIRM_WAIT + RETRY_OFFER_WAIT).as_secs();
    for at in 1..=stopped {
        let now = t0() + second * u32::try_from(at).unwrap();
        let out = c.m.handle(now, Input::Tick);
        let unsecured = out.iter().any(|a| matches!(a, Action::Unsecured));
        assert_eq!(unsecured, at == stopped, "after {at} s");
        let asks = at == RESUME_CONFIRM_WAIT.as_secs() || at == stopped;
        assert_eq!(announces(&out).len(), usize::from(asks), "after {at} s");
        c.m.handle(now, Input::Resumed);
        if at == 2 {
            c.m.handle(now, Input::PeerLeft(uid(4)));
        }
    }
}

/// Without a leave a resume only asks once more, and nothing stops.
#[test]
fn a_resume_alone_never_stops_sending() {
    let (mut c, own) = joined_member(2, &[1, 2]);
    let holder = FakePeer::new(1);
    c.m.handle(t0(), Input::Announce(holder.announce(true, true)));
    let key = RoomKey::generate().unwrap();
    let offer = holder.offer(uid(2), &own, &key, 1, OfferVersion::V3, Placement::LEGACY);
    c.m.handle(t0(), Input::Offer(offer));
    c.m.handle(t0(), Input::Resumed);
    let now = t0() + RESUME_CONFIRM_WAIT;
    assert_eq!(announces(&c.m.handle(now, Input::Tick)).len(), 1);
    let out = c.m.handle(now + FIRST_OFFER_WAIT, Input::Tick);
    assert!(announces(&out).is_empty() && c.m.is_secured());
}

/// The new key a holder still had to make comes from the one it stands down
/// for, or sending stops as for any member.
#[test]
fn a_holder_that_stands_down_after_a_leave_waits_for_the_new_key() {
    let (mut c, own) = joined_holder(2, &[2, 3, 4]);
    let lower = FakePeer::new(1);
    for id in [3, 4] {
        c.m.handle(
            t0(),
            Input::Announce(FakePeer::new(id).announce(true, true)),
        );
    }
    c.m.handle(t0(), Input::PeerLeft(uid(3)));
    let serial = join(&c).serial;
    // Too soon after the last new key: this one waits.
    c.m.handle(t0(), Input::PeerLeft(uid(4)));
    assert_eq!(join(&c).serial, serial);
    c.m.handle(t0(), Input::Announce(lower.announce(true, true)));
    assert_eq!(join(&c).role, KeyRole::Member);
    let asked = t0() + RESUME_CONFIRM_WAIT;
    assert_eq!(announces(&c.m.handle(asked, Input::Tick)).len(), 1);
    let stopped = asked + RETRY_OFFER_WAIT;
    let out = c.m.handle(stopped, Input::Tick);
    assert!(out.iter().any(|a| matches!(a, Action::Unsecured)));
    let key = RoomKey::generate().unwrap();
    let offer = lower.offer(uid(2), &own, &key, 1, OfferVersion::V3, Placement::LEGACY);
    let out = c.m.handle(stopped, Input::Offer(offer));
    assert!(out.iter().any(|a| matches!(a, Action::Secured)));
}

/// With nobody gone there is nothing to wait for.
#[test]
fn a_holder_that_stands_down_goes_on_with_its_key() {
    let (mut c, _) = joined_holder(2, &[2, 3]);
    for id in [3, 1] {
        c.m.handle(
            t0(),
            Input::Announce(FakePeer::new(id).announce(true, true)),
        );
    }
    assert_eq!(join(&c).role, KeyRole::Member);
    let out = c.m.handle(t0() + FIRST_OFFER_WAIT * 2, Input::Tick);
    assert!(announces(&out).is_empty() && c.m.is_secured());
}

// ── Key slots (e2eeWorker.test.ts) ──────────────────────────────────────────

fn fk(b: u8) -> FrameKey {
    FrameKey(Zeroizing::new(vec![b]))
}

fn staged(slot: KeySlot) -> Placement {
    Placement { slot, stage: true }
}

fn slot_log(out: &[Action]) -> Vec<String> {
    out.iter()
        .map(|a| match a {
            Action::SetKey {
                slot,
                material,
                send,
            } => format!("set {} {} {}", slot.index(), material.expose()[0], send),
            Action::SendWith(s) => format!("use {}", s.index()),
            _ => String::new(),
        })
        .collect()
}

#[test]
fn a_staged_key_is_sent_with_only_after_the_switch_delay() {
    let mut s = Slots::new();
    let now = t0();
    let mut out = Vec::new();
    s.install(now, fk(4), staged(KeySlot::One), &mut out);
    assert_eq!(slot_log(&out), vec!["set 1 4 false"]);
    out.clear();
    s.tick(now + KEY_SWITCH_DELAY - Duration::from_millis(1), &mut out);
    assert!(out.is_empty());
    s.tick(now + KEY_SWITCH_DELAY, &mut out);
    assert_eq!(slot_log(&out), vec!["use 1"]);
    assert_eq!(s.send_slot(), KeySlot::One);
}

#[test]
fn a_newer_key_before_the_switch_replaces_the_pending_switch() {
    let mut s = Slots::new();
    let now = t0();
    let half = KEY_SWITCH_DELAY / 2;
    let mut out = Vec::new();
    s.install(now, fk(4), staged(KeySlot::One), &mut out);
    s.install(now + half, fk(5), staged(KeySlot::One), &mut out);
    out.clear();
    s.tick(now + KEY_SWITCH_DELAY, &mut out);
    assert!(out.is_empty());
    s.tick(now + half + KEY_SWITCH_DELAY, &mut out);
    assert_eq!(slot_log(&out), vec!["use 1"]);
}

#[test]
fn a_key_staged_into_the_old_slot_catches_up_first() {
    let mut s = Slots::new();
    let now = t0();
    let mut out = Vec::new();
    s.install(now, fk(4), staged(KeySlot::One), &mut out);
    out.clear();
    s.install(now, fk(5), staged(KeySlot::Zero), &mut out);
    assert_eq!(slot_log(&out), vec!["use 1", "set 0 5 false"]);
    assert_eq!(s.send_slot(), KeySlot::One);
    out.clear();
    s.tick(now + KEY_SWITCH_DELAY, &mut out);
    assert_eq!(slot_log(&out), vec!["use 0"]);
}

#[test]
fn staging_into_the_slot_being_sent_on_is_a_switch_at_once() {
    let mut s = Slots::new();
    let now = t0();
    let mut out = Vec::new();
    s.install(now, fk(4), staged(KeySlot::Zero), &mut out);
    s.install(
        now,
        fk(6),
        Placement {
            slot: KeySlot::One,
            stage: false,
        },
        &mut out,
    );
    assert_eq!(slot_log(&out), vec!["set 0 4 true", "set 1 6 true"]);
    assert_eq!(s.send_slot(), KeySlot::One);
    assert_eq!(s.switch_due(), None);
}

#[test]
fn a_new_join_starts_on_slot_zero_with_no_pending_switch() {
    let (mut c, _) = joined_holder(1, &[1, 2]);
    c.m.handle(t0(), Input::Announce(FakePeer::new(2).announce(true, true)));
    let due = join(&c).rotation_due.unwrap();
    c.m.handle(due, Input::Tick);
    assert!(join(&c).slots.switch_due().is_some());
    let out = c.m.handle(
        due,
        Input::JoinStarted {
            role: KeyRole::Holder,
        },
    );
    assert!(matches!(out[0], Action::ClearKeys));
    assert_eq!(set_keys(&out)[0].0, KeySlot::Zero);
    assert_eq!(join(&c).slots.switch_due(), None);
}

// ── Resume (section 9.4) ────────────────────────────────────────────────────

#[test]
fn a_resumed_holder_announces_and_offers_every_peer_again() {
    let (mut c, _) = joined_holder(1, &[1, 2, 3]);
    for id in [2, 3] {
        c.m.handle(
            t0(),
            Input::Announce(FakePeer::new(id).announce(true, true)),
        );
    }
    let out = c.m.handle(t0(), Input::Resumed);
    assert_eq!(announces(&out).len(), 1);
    assert_eq!(offer_targets(&out), vec![uid(2), uid(3)]);
    assert!(set_keys(&out).is_empty());
}

#[test]
fn a_resumed_member_announces_and_once_more_if_no_offer_confirms_its_key() {
    let (mut c, own) = joined_member(2, &[1, 2]);
    let holder = FakePeer::new(1);
    c.m.handle(t0(), Input::Announce(holder.announce(true, true)));
    let key = RoomKey::generate().unwrap();
    c.m.handle(
        t0(),
        Input::Offer(holder.offer(uid(2), &own, &key, 1, OfferVersion::V3, Placement::LEGACY)),
    );
    let now = t0();
    assert_eq!(announces(&c.m.handle(now, Input::Resumed)).len(), 1);
    let out = c.m.handle(now + RESUME_CONFIRM_WAIT, Input::Tick);
    assert_eq!(announces(&out).len(), 1);

    // A fresh offer before the deadline confirms it: nothing more.
    c.m.handle(now, Input::Resumed);
    c.m.handle(
        now,
        Input::Offer(holder.offer(uid(2), &own, &key, 1, OfferVersion::V3, Placement::LEGACY)),
    );
    assert!(announces(&c.m.handle(now + RESUME_CONFIRM_WAIT, Input::Tick)).is_empty());
}

#[test]
fn a_lost_resync_announces_and_replays_the_stored_announces() {
    let (mut c, _) = joined_holder(1, &[1, 2]);
    let p = FakePeer::new(2);
    let out = c.m.handle(
        t0(),
        Input::Resync {
            roster: vec![uid(1), uid(2)],
            announces: vec![p.announce(true, true)],
            lost: true,
        },
    );
    assert_eq!(announces(&out).len(), 1);
    assert_eq!(offer_targets(&out), vec![uid(2)]);
}

// ── Several clients through a relaying server ───────────────────────────────

#[derive(Default)]
struct Provider {
    slots: [Option<Vec<u8>>; 2],
    send: usize,
}

impl Provider {
    fn apply(&mut self, a: &Action) {
        match a {
            Action::SetKey {
                slot,
                material,
                send,
            } => {
                let i = usize::from(slot.index());
                self.slots[i] = Some(material.expose().to_vec());
                if *send {
                    self.send = i;
                }
            }
            Action::SendWith(s) => self.send = usize::from(s.index()),
            Action::ClearKeys => *self = Self::default(),
            _ => {}
        }
    }

    fn sending(&self) -> Option<&Vec<u8>> {
        self.slots[self.send].as_ref()
    }
}

struct Node {
    c: Client,
    keys: Provider,
    failed: Option<E2eeFailure>,
}

/// Relays like the server: announces to everyone else in the call (stored
/// for late joiners), offers only from the lowest id to a member.
struct Net {
    now: Instant,
    nodes: BTreeMap<UserId, Node>,
    roster: BTreeSet<UserId>,
    stored: BTreeMap<UserId, PeerAnnounce>,
    inbox: VecDeque<(UserId, Input)>,
}

impl Net {
    fn new() -> Self {
        Self {
            now: t0(),
            nodes: BTreeMap::new(),
            roster: BTreeSet::new(),
            stored: BTreeMap::new(),
            inbox: VecDeque::new(),
        }
    }

    fn join(&mut self, id: i64) {
        let id = uid(id);
        self.nodes.entry(id).or_insert_with(|| Node {
            c: client(id.get()),
            keys: Provider::default(),
            failed: None,
        });
        self.roster.insert(id);
        let role = if self.roster.first() == Some(&id) {
            KeyRole::Holder
        } else {
            KeyRole::Member
        };
        for other in self.roster.iter().filter(|o| **o != id) {
            self.inbox.push_back((*other, Input::PeerJoined(id)));
        }
        self.inbox.push_back((id, Input::JoinStarted { role }));
        self.inbox
            .push_back((id, Input::Roster(self.roster.iter().copied().collect())));
        for (user, a) in &self.stored {
            if *user != id {
                self.inbox.push_back((id, Input::Announce(a.clone())));
            }
        }
        self.run();
    }

    fn leave(&mut self, id: i64) {
        let id = uid(id);
        self.roster.remove(&id);
        self.stored.remove(&id);
        self.inbox.push_back((id, Input::Ended));
        for other in &self.roster {
            self.inbox.push_back((*other, Input::PeerLeft(id)));
        }
        self.run();
    }

    fn resume(&mut self, id: i64) {
        self.inbox.push_back((uid(id), Input::Resumed));
        self.run();
    }

    fn run(&mut self) {
        while let Some((to, input)) = self.inbox.pop_front() {
            let Some(node) = self.nodes.get_mut(&to) else {
                continue;
            };
            let out = node.c.m.handle(self.now, input);
            for a in &out {
                node.keys.apply(a);
                match a {
                    Action::Failed(why) => node.failed = Some(*why),
                    Action::Send(frame @ OutboundSignal::Announce { .. }) => {
                        let pa = as_peer_announce(to, frame);
                        self.stored.insert(to, pa.clone());
                        for other in self.roster.iter().filter(|o| **o != to) {
                            self.inbox.push_back((*other, Input::Announce(pa.clone())));
                        }
                    }
                    Action::Send(OutboundSignal::Offer {
                        target,
                        encrypted_key,
                        iv,
                    }) if self.roster.first() == Some(&to) && self.roster.contains(target) => {
                        self.inbox.push_back((
                            *target,
                            Input::Offer(PeerOffer {
                                from: to,
                                encrypted_key: encrypted_key.clone(),
                                iv: iv.clone(),
                            }),
                        ));
                    }
                    _ => {}
                }
            }
        }
    }

    fn advance(&mut self, by: Duration) {
        self.now += by;
        let ids: Vec<UserId> = self.nodes.keys().copied().collect();
        for id in ids {
            self.inbox.push_back((id, Input::Tick));
        }
        self.run();
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            self.advance(KEY_SWITCH_DELAY);
        }
    }

    /// Everyone in the call sends with one and the same key.
    fn agreed_key(&self) -> Vec<u8> {
        let mut keys = self.roster.iter().map(|id| {
            let n = &self.nodes[id];
            assert_eq!(n.failed, None, "{id:?} failed");
            assert!(n.c.m.is_secured(), "{id:?} waits for a key");
            n.keys.sending().cloned().expect("a key")
        });
        let first = keys.next().unwrap();
        for k in keys {
            assert_eq!(k, first);
        }
        first
    }
}

#[test]
fn clients_agree_on_one_key_through_joins_a_holder_leave_and_a_resume() {
    let mut net = Net::new();
    net.join(1);
    net.join(2);
    net.join(3);
    net.settle();
    let k1 = net.agreed_key();

    // The holder leaves: 2 takes over and rotates; 3 follows.
    net.leave(1);
    net.settle();
    assert_eq!(net.nodes[&uid(2)].c.m.role(), Some(KeyRole::Holder));
    let k2 = net.agreed_key();
    assert_ne!(k1, k2);

    // A lower id joins: it becomes the holder and 2 stands down.
    net.join(1);
    net.settle();
    assert_eq!(net.nodes[&uid(2)].c.m.role(), Some(KeyRole::Member));
    let k3 = net.agreed_key();
    assert_ne!(k2, k3);

    // A member resumes; the periodic rotation still reaches everyone.
    net.resume(3);
    net.settle();
    assert_eq!(net.agreed_key(), k3);
    net.advance(ROTATION_INTERVAL);
    net.settle();
    let k4 = net.agreed_key();
    assert_ne!(k3, k4);

    // A member leaves: membership forward secrecy.
    net.leave(3);
    net.settle();
    assert_ne!(net.agreed_key(), k4);
}

#[test]
fn a_resumed_holder_keeps_everyone_on_its_key() {
    let mut net = Net::new();
    net.join(1);
    net.join(2);
    net.settle();
    let k = net.agreed_key();
    net.resume(1);
    net.resume(2);
    net.settle();
    assert_eq!(net.agreed_key(), k);
}

// ── Properties ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
enum RosterOp {
    Join(i64),
    Leave(i64),
    Snapshot(Vec<i64>),
    Announce(i64),
}

fn roster_op(max: i64) -> impl Strategy<Value = RosterOp> {
    prop_oneof![
        (1..max).prop_map(RosterOp::Join),
        (1..max).prop_map(RosterOp::Leave),
        proptest::collection::vec(1..max, 0..12).prop_map(RosterOp::Snapshot),
        (1..max).prop_map(RosterOp::Announce),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn the_lowest_id_takes_the_key_and_keeps_it_until_a_lower_one_is_verified(
        me in 1i64..20,
        first in proptest::collection::vec(1i64..20, 0..8),
        ops in proptest::collection::vec(roster_op(20), 0..30),
    ) {
        let mut c = client(me);
        let now = t0();
        c.m.handle(now, Input::JoinStarted { role: KeyRole::Member });
        c.m.handle(now, Input::Roster(first.iter().map(|i| uid(*i)).collect()));
        let mut model: BTreeSet<i64> = first.into_iter().filter(|i| *i != me).collect();
        let people: BTreeMap<i64, FakePeer> = (1..20).map(|i| (i, FakePeer::new(i))).collect();
        let (mut keyed, mut retired) = (BTreeSet::<i64>::new(), BTreeSet::<i64>::new());
        let mut holder = model.first().is_none_or(|l| me < *l);
        for op in ops {
            match op {
                RosterOp::Announce(i) => {
                    let announce = people[&i].announce(true, true);
                    c.m.handle(now, Input::Announce(announce));
                    // A key from before its owner left is not taken again.
                    if i != me && !retired.contains(&i) { keyed.insert(i); }
                }
                RosterOp::Join(i) => {
                    c.m.handle(now, Input::PeerJoined(uid(i)));
                    if i != me { model.insert(i); }
                }
                RosterOp::Leave(i) => {
                    c.m.handle(now, Input::PeerLeft(uid(i)));
                    model.remove(&i);
                    if keyed.remove(&i) { retired.insert(i); }
                }
                RosterOp::Snapshot(list) => {
                    c.m.handle(now, Input::Roster(list.iter().map(|i| uid(*i)).collect()));
                    model = list.into_iter().filter(|i| *i != me).collect();
                    let gone: Vec<i64> = keyed.difference(&model).copied().collect();
                    for i in gone { keyed.remove(&i); retired.insert(i); }
                }
            }
            if keyed.first().is_some_and(|l| *l < me) {
                holder = false;
            } else if model.first().is_none_or(|l| me < *l) {
                holder = true;
            }
            let want = if holder { KeyRole::Holder } else { KeyRole::Member };
            prop_assert_eq!(c.m.role(), Some(want));
        }
    }

    #[test]
    fn an_epoch_below_the_mark_is_never_applied(
        epochs in proptest::collection::vec(0u64..50, 1..20),
    ) {
        let (mut c, own) = joined_member(2, &[1, 2]);
        let holder = FakePeer::new(1);
        c.m.handle(t0(), Input::Announce(holder.announce(true, true)));
        let mut mark: Option<u64> = None;
        for e in epochs {
            let key = RoomKey::generate().unwrap();
            let out = c.m.handle(t0(), Input::Offer(
                holder.offer(uid(2), &own, &key, e, OfferVersion::V3, Placement::LEGACY),
            ));
            let applied = !set_keys(&out).is_empty();
            prop_assert_eq!(applied, mark.is_none_or(|m| e >= m));
            if applied {
                mark = Some(e);
            } else {
                prop_assert_eq!(refused(&out), vec![E2eeFailure::EpochRollback]);
            }
        }
    }

    #[test]
    fn no_key_is_ever_set_from_an_unverified_or_unpinned_peer(
        kinds in proptest::collection::vec(0u8..5, 1..6),
    ) {
        let (mut c, own) = joined_member(10, &[1, 2, 3, 4, 5, 6, 10]);
        for (i, kind) in kinds.iter().enumerate() {
            let id = i64::try_from(i).unwrap() + 1;
            let peer = FakePeer::new(id);
            let mut a = peer.announce(true, true);
            c.book.broken.store(*kind == 3, Ordering::Relaxed);
            match kind {
                1 => a.signature = FakePeer::new(id).announce(true, true).signature,
                2 => a.identity_public_key = None,
                4 => {
                    let mut full = PinSet::new();
                    for _ in 0..5 {
                        full.add_verified(IdentityKey::generate().unwrap().public());
                    }
                    let current = match c.book.read(uid(id)) {
                        PinRead::Pinned(t) => Some(t),
                        _ => None,
                    };
                    c.book.write(uid(id), current, Arc::from(full.encode()));
                }
                _ => {}
            }
            let out = c.m.handle(t0(), Input::Announce(a));
            let trust = trusts(&out).first().map(|t| t.1);
            let key = RoomKey::generate().unwrap();
            let out = c.m.handle(t0(), Input::Offer(
                holder_offer(&peer, &own, &key),
            ));
            let ok = matches!(trust, Some(PeerTrust::FirstSight | PeerTrust::Verified | PeerTrust::NewDevice));
            prop_assert_eq!(ok, *kind == 0);
            prop_assert_eq!(!set_keys(&out).is_empty(), ok);
        }
    }

    #[test]
    fn roster_churn_keeps_state_bounded(
        ops in proptest::collection::vec((0u8..4, 1i64..400), 0..500),
    ) {
        let (mut c, _) = joined_holder(1, &[1]);
        let now = t0();
        let mut peers: BTreeMap<i64, FakePeer> = BTreeMap::new();
        for (op, id) in ops {
            match op {
                0 => { c.m.handle(now, Input::PeerJoined(uid(id))); }
                1 => { c.m.handle(now, Input::PeerLeft(uid(id))); peers.remove(&id); }
                _ => {
                    let p = peers.entry(id).or_insert_with(|| FakePeer::new(id));
                    if op == 3 { p.rekey(); }
                    c.m.handle(now, Input::Announce(p.announce(true, true)));
                }
            }
            let j = join(&c);
            prop_assert!(j.roster.len() <= MAX_PEERS);
            prop_assert!(j.peers.len() <= MAX_PEERS);
            prop_assert!(j.announces.len() <= MAX_PEERS);
            prop_assert!(j.trust.len() <= MAX_PEERS);
            prop_assert!(j.queue.len() <= MAX_PEERS);
            prop_assert!(j.sent.len() <= OFFER_BUDGET);
            prop_assert!(j.retired.len() <= MAX_RETIRED_KEYS);
        }
    }
}

fn holder_offer(peer: &FakePeer, own: &PeerAnnounce, key: &RoomKey) -> PeerOffer {
    peer.offer(uid(10), own, key, 1, OfferVersion::V3, Placement::LEGACY)
}
