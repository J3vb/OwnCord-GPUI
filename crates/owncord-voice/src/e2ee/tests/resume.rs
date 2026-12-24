//! Resume and resync (section 9.4).

use super::*;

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
