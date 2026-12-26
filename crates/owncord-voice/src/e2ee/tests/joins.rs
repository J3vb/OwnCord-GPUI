//! Identity and own announce, and a join that cannot start
//! (`e2eeIdentity.test.ts`).

use super::*;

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

/// A server owner can set a voice room's limit to 1,000.
#[test]
fn everybody_in_a_large_room_gets_the_key() {
    let (mut c, _) = joined_holder(1, &[1]);
    let mut now = t0();
    let all: BTreeSet<UserId> = (2..252).map(uid).collect();
    let mut offered = BTreeSet::new();
    for user in &all {
        let peer = FakePeer::new(user.get());
        c.m.handle(now, Input::PeerJoined(*user));
        let out = c.m.handle(now, Input::Announce(peer.announce(true, true)));
        offered.extend(offer_targets(&out));
    }
    for _ in 0..10 {
        now += OFFER_WINDOW;
        offered.extend(offer_targets(&c.m.handle(now, Input::Tick)));
    }
    assert_eq!(offered, all);
}

#[test]
fn a_room_over_the_limit_keeps_the_lowest_ids() {
    let (mut c, _) = joined_member(2_000, &[2_000]);
    for id in (1..=1_100).rev() {
        c.m.handle(t0(), Input::PeerJoined(uid(id)));
    }
    let j = join(&c);
    assert_eq!(j.roster.len(), MAX_PEERS);
    assert_eq!(j.roster.keys().next(), Some(&uid(1)));
}
