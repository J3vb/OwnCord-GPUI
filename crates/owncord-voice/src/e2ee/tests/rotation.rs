//! Rotation of the room key (`e2eeEpoch.test.ts`, `e2eeLeave.ts`).

use super::*;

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
    let offer = |to, epoch, key| {
        let version = OfferVersion::V3;
        Input::Offer(holder.offer(uid(2), to, key, epoch, version, Placement::LEGACY))
    };
    c.m.handle(now, offer(&own, 1, &key));
    c.m.handle(now, Input::PeerLeft(uid(3)));
    c.m.handle(now + RESUME_CONFIRM_WAIT / 2, Input::PeerLeft(uid(4)));
    let out = c.m.handle(now + RESUME_CONFIRM_WAIT, Input::Tick);
    assert_eq!(announces(&out).len(), 1, "no key after a leave");
    let own = as_peer_announce(uid(2), announces(&out)[0]);

    let now = now + RESUME_CONFIRM_WAIT;
    c.m.handle(now, offer(&own, 1, &key));
    let out = c.m.handle(now + KEY_STALE_AFTER, Input::Tick);
    assert_eq!(announces(&out).len(), 1, "no periodic key");
    assert_eq!(c.m.next_deadline(), Some(now + KEY_STALE_AFTER * 2));
    let later = now + KEY_STALE_AFTER + RESUME_CONFIRM_WAIT;
    c.m.handle(later, offer(&own, 2, &RoomKey::generate().unwrap()));
    let out = c.m.handle(now + KEY_STALE_AFTER * 2, Input::Tick);
    assert!(announces(&out).is_empty(), "the new key restarts the wait");
}
