//! Offers received and offers sent (`e2eeOffer.test.ts`, `e2eeAnnounce.ts`).

use super::*;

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
    let now = t0();
    let out = c.m.handle(now, Input::PeerJoined(uid(3)));
    assert!(offers(&out).is_empty());
    let out = c.m.handle(now + SHOWN_BEFORE_KEY, Input::Tick);
    assert_eq!(offer_targets(&out), vec![uid(3)]);
}

/// Somebody who comes into the running call and is gone again before their
/// row was up for its time never gets the key, in whatever order it came.
#[test]
fn who_comes_and_goes_at_once_is_offered_no_key() {
    let ms = Duration::from_millis;
    for state_first in [true, false] {
        let (mut c, _) = joined_holder(1, &[1, 2]);
        c.m.handle(t0(), Input::Announce(FakePeer::new(2).announce(true, true)));
        let now = t0();
        let mut came = [
            Input::PeerJoined(uid(99)),
            Input::Announce(FakePeer::new(99).announce(true, true)),
        ];
        if !state_first {
            came.reverse();
        }
        let mut out = Vec::new();
        for (at, input) in came.into_iter().enumerate() {
            out.extend(c.m.handle(now + ms(at as u64 * 50), input));
        }
        out.extend(c.m.handle(now + SHOWN_BEFORE_KEY - ms(1), Input::Tick));
        assert!(offers(&out).is_empty(), "{state_first}");
        let left = now + SHOWN_BEFORE_KEY - ms(1);
        let out = c.m.handle(left, Input::PeerLeft(uid(99)));
        assert_eq!(set_keys(&out).len(), 1, "a leave makes a new key");
        assert_eq!(offer_targets(&out), vec![uid(2)], "at once");
        // Back: the time starts over.
        c.m.handle(left, Input::PeerJoined(uid(99)));
        let out = c.m.handle(
            left,
            Input::Announce(FakePeer::new(99).announce(true, true)),
        );
        assert!(offers(&out).is_empty());
        assert_eq!(c.m.next_deadline(), Some(left + SHOWN_BEFORE_KEY));
        let out = c.m.handle(left + SHOWN_BEFORE_KEY, Input::Tick);
        assert_eq!(offer_targets(&out), vec![uid(99)]);
    }
}

/// Only somebody new waits: not who was there when this holder joined, nor
/// who a later roster lists again.
#[test]
fn who_was_there_when_the_holder_joined_is_offered_the_key_at_once() {
    let mut c = client(1);
    let now = t0();
    let role = KeyRole::Holder;
    c.m.handle(now, Input::JoinStarted { role });
    let announce = |id| Input::Announce(FakePeer::new(id).announce(true, true));
    c.m.handle(now, Input::PeerJoined(uid(2)));
    assert_eq!(offer_targets(&c.m.handle(now, announce(2))), vec![uid(2)]);
    c.m.handle(now, Input::Roster(vec![uid(1), uid(2), uid(3)]));
    assert_eq!(offer_targets(&c.m.handle(now, announce(3))), vec![uid(3)]);

    c.m.handle(now, Input::Roster((1..=4).map(uid).collect()));
    assert!(offers(&c.m.handle(now, announce(4))).is_empty());
    let out = c.m.handle(now, Input::Resumed);
    assert_eq!(offer_targets(&out), vec![uid(2), uid(3)]);
    let later = now + SHOWN_BEFORE_KEY;
    let again = Input::Roster((1..=4).map(uid).collect());
    assert_eq!(offer_targets(&c.m.handle(later, again)), vec![uid(4)]);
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
