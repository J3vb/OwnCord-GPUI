//! What a client does after somebody with the key left, while no new one
//! comes.

use super::*;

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
    let offer = |to, epoch, slot, stage| {
        let key = RoomKey::generate().unwrap();
        let placement = Placement { slot, stage };
        Input::Offer(holder.offer(uid(2), to, &key, epoch, OfferVersion::V3, placement))
    };
    let mut now = t0();
    c.m.handle(now, offer(&own, 1, KeySlot::Zero, false));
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
    let own = as_peer_announce(uid(2), announces(&out)[0]);
    c.m.handle(now, Input::Resumed);
    assert!(!c.m.is_secured());

    // The new key is sent with at once, not after the old one.
    let out = c.m.handle(now, offer(&own, 2, KeySlot::One, true));
    assert!(secured(&out));
    assert!(matches!(set_keys(&out)[..], [(KeySlot::One, _, true)]));
    let out = c.m.handle(now + FIRST_OFFER_WAIT, Input::Tick);
    assert!(announces(&out).is_empty() && !unsecured(&out));
}

/// The key this member has, handed to it once more, is no answer to a leave
/// unless it comes for the new ephemeral key this member asks with.
#[test]
fn after_a_leave_only_an_answer_confirms_the_same_key() {
    let unsecured = |out: &[Action]| out.iter().any(|a| matches!(a, Action::Unsecured));
    for answered in [false, true] {
        let (mut c, own) = joined_member(2, &[1, 2, 3]);
        let holder = FakePeer::new(1);
        for p in [&holder, &FakePeer::new(3)] {
            c.m.handle(t0(), Input::Announce(p.announce(true, true)));
        }
        let key = RoomKey::generate().unwrap();
        let offer = |to: &PeerAnnounce| {
            holder.offer(uid(2), to, &key, 1, OfferVersion::V3, Placement::LEGACY)
        };
        let first = offer(&own);
        c.m.handle(t0(), Input::Offer(first.clone()));
        c.m.handle(t0(), Input::PeerLeft(uid(3)));
        c.m.handle(t0(), Input::Offer(first.clone()));

        let asked = t0() + RESUME_CONFIRM_WAIT;
        let out = c.m.handle(asked, Input::Tick);
        let anew = as_peer_announce(uid(2), announces(&out)[0]);
        assert_ne!(anew.public_key, own.public_key);
        let out = c.m.handle(asked, Input::Offer(first));
        assert_eq!(refused(&out), [E2eeFailure::BadFormat]);
        if answered {
            c.m.handle(asked, Input::Offer(offer(&anew)));
        }
        let out = c.m.handle(asked + RETRY_OFFER_WAIT, Input::Tick);
        assert_eq!(unsecured(&out), !answered);
        assert_eq!(c.m.is_secured(), answered);
        // It asks with that one until it has an answer.
        for again in announces(&out) {
            assert_eq!(as_peer_announce(uid(2), again).public_key, anew.public_key);
        }
        let out =
            c.m.handle(asked + RETRY_OFFER_WAIT, Input::Offer(offer(&anew)));
        assert!(refused(&out).is_empty() && c.m.is_secured());
    }
}

/// A key this member had before another holder gave it a new one does not
/// come back, whoever left or not. Made for the ephemeral key this member asks
/// with after a leave, it is what its sender goes by now, and counts.
#[test]
fn a_key_from_an_earlier_holder_comes_back_only_as_an_answer() {
    for left in [None, Some(9), Some(1)] {
        let (mut c, own) = joined_member(3, &[2, 3, 9]);
        let (first, second) = (FakePeer::new(2), FakePeer::new(1));
        for p in [&first, &FakePeer::new(9)] {
            c.m.handle(t0(), Input::Announce(p.announce(true, true)));
        }
        let [old, new] = [(); 2].map(|()| RoomKey::generate().unwrap());
        let offer = |from: &FakePeer, to: &PeerAnnounce, key: &RoomKey| {
            Input::Offer(from.offer(uid(3), to, key, 1, OfferVersion::V3, Placement::LEGACY))
        };
        let recorded = offer(&first, &own, &old);
        c.m.handle(t0(), recorded.clone());
        c.m.handle(t0(), Input::PeerJoined(uid(1)));
        c.m.handle(t0(), Input::Announce(second.announce(true, true)));
        let out = c.m.handle(t0(), offer(&second, &own, &new));
        assert_eq!(set_keys(&out)[0].1, material(&new));
        if let Some(left) = left {
            c.m.handle(t0(), Input::PeerLeft(uid(left)));
        }

        let out = c.m.handle(t0(), recorded);
        assert_eq!(refused(&out), [E2eeFailure::EpochRollback]);
        assert!(set_keys(&out).is_empty());
        let asked = t0() + RESUME_CONFIRM_WAIT;
        let out = c.m.handle(asked, Input::Tick);
        assert_eq!(announces(&out).len(), usize::from(left.is_some()));
        let anew = announces(&out).first().map(|a| as_peer_announce(uid(3), a));
        let out = c.m.handle(asked + RETRY_OFFER_WAIT, Input::Tick);
        let unsecured = out.iter().any(|a| matches!(a, Action::Unsecured));
        assert_eq!(unsecured, left.is_some());
        if let Some(anew) = anew {
            let out =
                c.m.handle(asked + RETRY_OFFER_WAIT, offer(&first, &anew, &old));
            assert_eq!(set_keys(&out)[0].1, material(&old));
            assert!(c.m.is_secured());
        }
    }
}

/// An offer of a key that was replaced makes this member ask with a new
/// ephemeral key at once, but once in a while only, and it never stops
/// sending over it. The offer that made it ask opens no more.
#[test]
fn a_replaced_key_is_asked_for_and_not_all_the_time() {
    let (mut c, own) = joined_member(3, &[1, 2, 3, 9]);
    let peers = [1, 2, 9].map(FakePeer::new);
    for p in &peers {
        c.m.handle(t0(), Input::Announce(p.announce(true, true)));
    }
    let [k1, k2] = [(); 2].map(|()| RoomKey::generate().unwrap());
    let offer = |from: &FakePeer, to: &PeerAnnounce, key: &RoomKey| {
        Input::Offer(from.offer(uid(3), to, key, 1, OfferVersion::V3, Placement::LEGACY))
    };
    let asks = |out: &[Action]| -> Vec<PeerAnnounce> {
        let own = announces(out).into_iter();
        own.map(|a| as_peer_announce(uid(3), a)).collect()
    };
    let now = t0();
    c.m.handle(now, offer(&peers[0], &own, &k1));
    c.m.handle(now, offer(&peers[1], &own, &k2));
    let again = offer(&peers[0], &own, &k1);
    let out = c.m.handle(now, again.clone());
    assert_eq!(refused(&out), [E2eeFailure::EpochRollback]);
    assert!(set_keys(&out).is_empty() && c.m.is_secured());
    let anew = asks(&out).remove(0);
    assert_ne!(anew.public_key, own.public_key);
    let out = c.m.handle(now, again);
    assert_eq!(refused(&out), [E2eeFailure::BadFormat]);
    assert!(asks(&out).is_empty());
    let out = c.m.handle(now, offer(&peers[0], &anew, &k1));
    assert_eq!(set_keys(&out)[0].1, material(&k1));

    // The other one too, too soon: it asks when the time is over.
    let other = offer(&peers[1], &anew, &k2);
    let out = c.m.handle(now, other.clone());
    assert_eq!(refused(&out), [E2eeFailure::EpochRollback]);
    assert!(asks(&out).is_empty());
    let later = now + REPLACED_KEY_WAIT;
    let out = c.m.handle(later, Input::Tick);
    assert_eq!(asks(&out)[0].public_key, anew.public_key);
    let out = c.m.handle(later, other);
    assert_ne!(asks(&out)[0].public_key, anew.public_key);
    // A leave does not wait for that time.
    c.m.handle(later, Input::PeerLeft(uid(9)));
    let out = c.m.handle(later + RESUME_CONFIRM_WAIT, Input::Tick);
    assert_eq!(asks(&out).len(), 1);
    assert!(c.m.is_secured());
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
    let (mut c, _) = joined_holder(2, &[2, 3, 4]);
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
    let own = as_peer_announce(uid(2), announces(&out)[0]);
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
