//! Properties that hold for any order of roster, announces and offers.

use super::*;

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
