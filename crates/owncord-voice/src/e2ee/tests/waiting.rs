//! Waiting for the first key, and who is in the call meanwhile
//! (`e2eeSetup.ts` `awaitHolderOffer`).

use super::*;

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

/// A listed holder that does not answer may have lost their connection: the
/// client says whom it waits for, goes on asking, and gives up in the end.
#[test]
fn a_member_waits_longer_for_a_silent_holder_but_not_for_ever() {
    let (mut c, _) = joined_member(2, &[1, 2]);
    let start = c.m.next_deadline().unwrap() - FIRST_OFFER_WAIT;
    let mut asked = Vec::new();
    let mut said = Vec::new();
    let failed_after = loop {
        let due = c.m.next_deadline().unwrap();
        let out = c.m.handle(due, Input::Tick);
        said.extend(waits_for(&out));
        if let Some(why) = failed(&out) {
            assert_eq!(why, E2eeFailure::NoRoomKey);
            break due - start;
        }
        assert_eq!(announces(&out).len(), 1);
        asked.push((due - start).as_secs());
    };
    assert_eq!(asked, [10, 15, 25, 35, 45, 55, 65]);
    assert_eq!(said, [Some(uid(1))], "once");
    assert_eq!(failed_after, GIVE_UP_AFTER);
}

#[test]
fn a_member_no_longer_waits_for_a_holder_that_answers_or_leaves() {
    for answers in [true, false] {
        let (mut c, own) = joined_member(2, &[1, 2]);
        let now = c.m.next_deadline().unwrap();
        assert_eq!(waits_for(&c.m.handle(now, Input::Tick)), [Some(uid(1))]);
        let out = if answers {
            let holder = FakePeer::new(1);
            c.m.handle(now, Input::Announce(holder.announce(true, true)));
            let key = RoomKey::generate().unwrap();
            let offer = holder.offer(uid(2), &own, &key, 1, OfferVersion::V3, Placement::LEGACY);
            c.m.handle(now, Input::Offer(offer))
        } else {
            c.m.handle(now, Input::PeerLeft(uid(1)))
        };
        assert_eq!(waits_for(&out), [None]);
        assert!(c.m.is_secured());
    }
}
