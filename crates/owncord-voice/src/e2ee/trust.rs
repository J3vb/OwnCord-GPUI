//! Announce verification and identity pins (E2E-2, E2E-5).
//!
//! Ported from J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/e2eePeerState.ts` (`verifyPeerAnnounce`,
//! `finalizeVerifiedPin`) and `Client/src/features/voice/e2eePinOutcome.ts`.

use std::sync::Arc;

use owncord_crypto::{
    AnnounceSignature, EphemeralPublic, IdentityPublicKey, PinOutcome, PinSet, VerifiedPeer,
    verify_announce,
};
use owncord_proto::UserId;
use owncord_voice_api::{PeerAnnounce, PeerTrust, PinBook, PinRead, PinWrite};

/// Compare-and-swap rounds before a pin write that keeps conflicting counts
/// as failed.
const PIN_WRITE_ATTEMPTS: usize = 3;

/// What checking one announce decided.
pub(crate) struct Checked {
    pub trust: PeerTrust,
    pub safety_number: Option<Arc<str>>,
    /// The key (base64) `safety_number` belongs to; set exactly when it is.
    pub key: Option<Arc<str>>,
    /// Set only when keys may be exchanged with the peer.
    pub peer: Option<VerifiedPeer>,
}

impl Checked {
    fn refused(trust: PeerTrust) -> Self {
        Self {
            trust,
            safety_number: None,
            key: None,
            peer: None,
        }
    }
}

/// Verifies `announce` and records its identity key in `pins`. Keys go
/// only to `Verified`, `FirstSight` and `NewDevice`.
pub(crate) fn check(pins: &dyn PinBook, announce: &PeerAnnounce) -> Checked {
    let user = announce.user;
    let Some(identity) = announce
        .identity_public_key
        .as_deref()
        .and_then(|text| IdentityPublicKey::from_base64(text).ok())
    else {
        return Checked::refused(PeerTrust::Unverified);
    };
    let verified = EphemeralPublic::from_base64(&announce.public_key)
        .and_then(|key| {
            AnnounceSignature::from_base64(&announce.signature)
                .and_then(|sig| verify_announce(&identity, user, key, &sig))
        })
        .ok();
    let Some(verified) = verified else {
        return Checked::refused(PeerTrust::Unverified);
    };
    let trust = pin(pins, user, &identity);
    let peer = match trust {
        PeerTrust::Verified | PeerTrust::FirstSight | PeerTrust::NewDevice => Some(verified),
        PeerTrust::Blocked => None,
        other => return Checked::refused(other),
    };
    Checked {
        trust,
        safety_number: Some(Arc::from(identity.safety_number().as_str())),
        key: Some(Arc::from(identity.to_base64())),
        peer,
    }
}

fn pin(pins: &dyn PinBook, user: UserId, identity: &IdentityPublicKey) -> PeerTrust {
    for _ in 0..PIN_WRITE_ATTEMPTS {
        let (mut set, expected) = match pins.read(user) {
            PinRead::Unavailable => return PeerTrust::StoreFailed,
            PinRead::Unpinned => (PinSet::new(), None),
            PinRead::Pinned(text) => match PinSet::decode(&text) {
                Some(set) => (set, Some(text)),
                None => return PeerTrust::StoreFailed,
            },
        };
        let trust = match set.add_verified(identity) {
            PinOutcome::Known if set.is_unacknowledged(identity) => return PeerTrust::NewDevice,
            PinOutcome::Known => return PeerTrust::Verified,
            PinOutcome::CapReached => return PeerTrust::Blocked,
            PinOutcome::FirstSight => PeerTrust::FirstSight,
            PinOutcome::NewDevice => PeerTrust::NewDevice,
        };
        match pins.write(user, expected, Arc::from(set.encode())) {
            PinWrite::Stored => return trust,
            PinWrite::Conflict => continue,
            PinWrite::Refused => return PeerTrust::StoreFailed,
        }
    }
    PeerTrust::StoreFailed
}
