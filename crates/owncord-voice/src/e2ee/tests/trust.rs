//! Announce verification and pinned keys (`e2eePeerState.test.ts`).

use super::*;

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

/// Fills the pins of `user` with five other keys.
fn full_pins(c: &Client, user: UserId) -> (PinSet, Arc<str>) {
    let mut set = PinSet::new();
    for _ in 0..5 {
        set.add_verified(IdentityKey::generate().unwrap().public());
    }
    let text: Arc<str> = Arc::from(set.encode());
    c.book.write(user, None, text.clone());
    (set, text)
}

/// What a blocked person sent was refused, so trusting them asks for the key
/// again: as a member, and as a holder who stands down for them.
#[test]
fn trusting_a_blocked_holder_asks_them_for_the_key() {
    for role in [KeyRole::Member, KeyRole::Holder] {
        let (mut c, own) = match role {
            KeyRole::Member => joined_member(3, &[2, 3]),
            KeyRole::Holder => joined_holder(3, &[3]),
        };
        let (mut set, text) = full_pins(&c, uid(1));
        if role == KeyRole::Member {
            let holder = FakePeer::new(2);
            c.m.handle(t0(), Input::Announce(holder.announce(true, true)));
            let key = RoomKey::generate().unwrap();
            let offer = holder.offer(uid(3), &own, &key, 1, OfferVersion::V3, Placement::LEGACY);
            c.m.handle(t0(), Input::Offer(offer));
        }
        assert!(c.m.is_secured());

        let lower = FakePeer::new(1);
        c.m.handle(t0(), Input::PeerJoined(uid(1)));
        c.m.handle(t0(), Input::Announce(lower.announce(true, true)));
        let key = RoomKey::generate().unwrap();
        let offer = lower.offer(uid(3), &own, &key, 1, OfferVersion::V3, Placement::LEGACY);
        let out = c.m.handle(t0(), Input::Offer(offer.clone()));
        assert_eq!(refused(&out), vec![E2eeFailure::UnpinnedKey]);

        set.confirm(lower.identity.public());
        c.book.write(uid(1), Some(text), Arc::from(set.encode()));
        let out = c.m.handle(t0(), Input::PinsChanged(uid(1)));
        assert_eq!(trusts(&out), vec![(uid(1), PeerTrust::Verified, true)]);
        assert_eq!(announces(&out).len(), 1, "{role:?}");
        assert_eq!(c.m.role(), Some(KeyRole::Member));
        let out = c.m.handle(t0(), Input::Offer(offer));
        assert_eq!(set_keys(&out).len(), 1, "their answer is taken");
        // Another look at the same pins asks nothing.
        let out = c.m.handle(t0(), Input::PinsChanged(uid(1)));
        assert!(announces(&out).is_empty());
    }
}

/// A join that ends because of the holder's key says whose it is; trusting
/// them in time saves it.
#[test]
fn a_join_whose_holder_is_blocked_ends_with_that_reason() {
    let (mut c, own) = joined_member(2, &[1, 2, 3]);
    let (mut set, text) = full_pins(&c, uid(1));
    let holder = FakePeer::new(1);
    let now = t0();
    c.m.handle(now, Input::Announce(holder.announce(true, true)));
    let retry = c.m.next_deadline().unwrap();
    let out = c.m.handle(retry, Input::Tick);
    assert_eq!(announces(&out).len(), 1);
    assert!(waits_for(&out).is_empty(), "their connection is fine");
    let end = c.m.next_deadline().unwrap();

    set.confirm(holder.identity.public());
    c.book.write(uid(1), Some(text), Arc::from(set.encode()));
    let trusted = end - Duration::from_millis(10);
    let out = c.m.handle(trusted, Input::PinsChanged(uid(1)));
    assert_eq!(announces(&out).len(), 1);
    assert!(
        c.m.handle(end, Input::Tick).is_empty(),
        "there is time for the answer"
    );
    let key = RoomKey::generate().unwrap();
    let offer = holder.offer(uid(2), &own, &key, 1, OfferVersion::V3, Placement::LEGACY);
    c.m.handle(end, Input::Offer(offer));
    assert!(c.m.is_secured());

    // Nobody trusts them in time.
    let (mut c, _) = joined_member(2, &[1, 2, 3]);
    full_pins(&c, uid(1));
    c.m.handle(now, Input::Announce(holder.announce(true, true)));
    let retry = c.m.next_deadline().unwrap();
    c.m.handle(retry, Input::Tick);
    let end = c.m.next_deadline().unwrap();
    let out = c.m.handle(end, Input::Tick);
    let [Action::ClearKeys, Action::HolderRefused(peer)] = out.as_slice() else {
        panic!("{out:?}");
    };
    assert_eq!((peer.user, peer.trust), (uid(1), PeerTrust::Blocked));
    assert!(peer.key.is_some() && peer.safety_number.is_some());
    assert_eq!(c.m.role(), None);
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
