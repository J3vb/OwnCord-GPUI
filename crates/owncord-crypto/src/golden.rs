//! Golden vectors made by the current client's own `e2eeCrypto.ts` and
//! `identityPins.ts` (`testdata/gen-vectors.mjs`).

use owncord_proto::UserId;
use serde_json::Value;

use crate::*;

fn vectors() -> Value {
    serde_json::from_str(include_str!("../testdata/vectors.json")).unwrap()
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap()
}

fn user(v: &Value, key: &str) -> UserId {
    UserId::new(v[key].as_i64().unwrap()).unwrap()
}

fn key(v: &Value, key: &str) -> EphemeralKey {
    EphemeralKey::from_scalar(&encoding::decode(text(v, key)).unwrap()).unwrap()
}

#[test]
fn announce_signature_and_safety_number_match() {
    let v = vectors();
    let identity = IdentityPublicKey::from_base64(text(&v, "identity_public")).unwrap();
    let eph = EphemeralPublic::from_base64(text(&v, "sender_ecdh_public")).unwrap();
    let sig = AnnounceSignature::from_base64(text(&v, "announce_signature")).unwrap();
    verify_announce(&identity, user(&v, "sender_user_id"), eph.clone(), &sig).unwrap();
    assert_eq!(
        verify_announce(&identity, user(&v, "recipient_user_id"), eph, &sig).unwrap_err(),
        CryptoError::BadSignature
    );
    assert_eq!(
        identity.safety_number().as_str(),
        text(&v, "identity_safety_number")
    );
    assert_eq!(identity.to_base64(), text(&v, "identity_public"));
}

#[test]
fn client_offers_open_with_every_field() {
    let v = vectors();
    let me = key(&v, "recipient_ecdh_private_d");
    assert_eq!(me.public().to_base64(), text(&v, "recipient_ecdh_public"));
    // The holder's key comes only through a verified announce.
    let holder = verify_announce(
        &IdentityPublicKey::from_base64(text(&v, "identity_public")).unwrap(),
        user(&v, "sender_user_id"),
        EphemeralPublic::from_base64(text(&v, "sender_ecdh_public")).unwrap(),
        &AnnounceSignature::from_base64(text(&v, "announce_signature")).unwrap(),
    )
    .unwrap();
    let recipient = user(&v, "recipient_user_id");
    let holder_as_other = VerifiedPeer::new(recipient, holder.key().clone());
    let room_key_text = text(&v, "room_key_text").as_bytes();
    for o in v["offers"].as_array().unwrap() {
        let offer = WrappedOffer {
            encrypted_key: text(o, "encrypted_key").into(),
            iv: text(o, "iv").into(),
        };
        let got = me
            .unwrap(&holder, recipient, &offer, OfferVersion::V1)
            .unwrap();
        assert_eq!(got.room_key.frame_key_material().as_slice(), room_key_text);
        assert_eq!(got.epoch.get(), o["epoch"].as_u64().unwrap());
        assert_eq!(
            got.placement,
            Placement {
                slot: KeySlot::try_from(o["slot"].as_u64().unwrap() as u8).unwrap(),
                stage: o["stage"].as_bool().unwrap(),
            }
        );
        let version = match o["version"].as_u64().unwrap() {
            1 => OfferVersion::V1,
            2 => OfferVersion::V2,
            _ => OfferVersion::V3,
        };
        assert_eq!(got.version, version);
        if version == OfferVersion::V3 {
            assert_eq!(
                me.unwrap(&holder_as_other, holder.user(), &offer, OfferVersion::V1)
                    .unwrap_err(),
                CryptoError::OpenFailed
            );
        }
    }
}

#[test]
fn our_offers_open_on_the_client_side_key_and_back() {
    // The holder side of the vectors is a client key too: what we wrap with
    // the recipient's scalar, the holder's scalar opens, for every layout.
    let v = vectors();
    let holder = key(&v, "sender_ecdh_private_d");
    let me = key(&v, "recipient_ecdh_private_d");
    let (me_id, holder_id) = (user(&v, "recipient_user_id"), user(&v, "sender_user_id"));
    let room = RoomKey::generate().unwrap();
    for version in [OfferVersion::V1, OfferVersion::V2, OfferVersion::V3] {
        let placement = if version == OfferVersion::V1 {
            Placement::LEGACY
        } else {
            Placement {
                slot: KeySlot::One,
                stage: true,
            }
        };
        let offer = me
            .wrap(
                &VerifiedPeer::new(holder_id, holder.public().clone()),
                me_id,
                &room,
                Epoch::new(3).unwrap(),
                version,
                placement,
            )
            .unwrap();
        let got = holder
            .unwrap(
                &VerifiedPeer::new(me_id, me.public().clone()),
                holder_id,
                &offer,
                version,
            )
            .unwrap();
        assert!(got.room_key.same_as(&room));
    }
}

#[test]
fn pin_text_matches_the_client() {
    let v = vectors();
    let p = &v["pins"];
    let keys: Vec<_> = p["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| IdentityPublicKey::from_base64(k.as_str().unwrap()).unwrap())
        .collect();
    let mut set = PinSet::new();
    assert_eq!(set.add_verified(&keys[0]), PinOutcome::FirstSight);
    assert_eq!(set.encode(), text(p, "first_sight"));
    assert_eq!(set.add_verified(&keys[1]), PinOutcome::NewDevice);
    assert_eq!(set.encode(), text(p, "second_device"));
    assert_eq!(PinSet::decode(text(p, "second_device")), Some(set));
}
