//! What one join attempt holds (its peers, its room key, what is still
//! queued or waited for) and the small rules over it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use owncord_crypto::{EphemeralKey, Epoch, Placement, RoomKey, VerifiedPeer};
use owncord_proto::UserId;
use owncord_voice_api::{KeyRole, OutboundSignal, PeerAnnounce, PeerSecurity};

use super::slots::Slots;
use super::{MAX_PEERS, MAX_RETIRED_KEYS};

pub(super) struct Peer {
    pub(super) verified: VerifiedPeer,
    pub(super) public_key: Arc<str>,
    pub(super) key_slots: bool,
    pub(super) bound_offers: bool,
    pub(super) high_water: Option<Epoch>,
}

pub(super) struct Room {
    pub(super) key: RoomKey,
    pub(super) placement: Placement,
    pub(super) serial: u64,
}

#[derive(Clone, Copy)]
pub(super) struct Queued {
    pub(super) target: UserId,
    pub(super) serial: u64,
    pub(super) staged: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Wait {
    pub(super) due: Instant,
    pub(super) retried: bool,
}

pub(super) struct Join {
    pub(super) ephemeral: EphemeralKey,
    pub(super) announce: OutboundSignal,
    pub(super) role: KeyRole,
    pub(super) snapshot_seen: bool,
    pub(super) roster: BTreeSet<UserId>,
    pub(super) announces: BTreeMap<UserId, PeerAnnounce>,
    pub(super) trust: BTreeMap<UserId, PeerSecurity>,
    pub(super) peers: BTreeMap<UserId, Peer>,
    pub(super) retired: VecDeque<(UserId, Arc<str>)>,
    /// Digests of the room keys made in this join.
    pub(super) made: VecDeque<String>,
    pub(super) room: Option<Room>,
    pub(super) serial: u64,
    pub(super) epoch: Epoch,
    pub(super) slots: Slots,
    pub(super) queue: VecDeque<Queued>,
    pub(super) sent: VecDeque<Instant>,
    pub(super) rotation_due: Option<Instant>,
    /// The last rotation as this holder; a next one waits for the switch.
    pub(super) rotated_at: Option<Instant>,
    pub(super) wait: Option<Wait>,
    pub(super) confirm: Option<(Instant, u64)>,
    pub(super) stale_at: Option<Instant>,
    pub(super) secured: bool,
}

pub(super) fn replaced_or_new(j: &Join, user: UserId, a: &PeerAnnounce) -> bool {
    j.peers
        .get(&user)
        .is_none_or(|peer| peer.public_key != a.public_key)
}

/// The lowest id of the roster, the verified announcers and `me`.
pub(super) fn lowest_id(j: &Join, me: UserId) -> UserId {
    [j.roster.first(), j.peers.keys().next(), Some(&me)]
        .into_iter()
        .flatten()
        .min()
        .copied()
        .unwrap_or(me)
}

pub(super) fn stand_down(j: &mut Join) {
    j.role = KeyRole::Member;
    j.rotation_due = None;
    j.rotated_at = None;
    j.queue.clear();
}

/// What is kept of a key to know it again.
pub(super) fn digest(key: &RoomKey) -> String {
    owncord_crypto::sha256_hex(&key.frame_key_material())
}

pub(super) fn enqueue(j: &mut Join, target: UserId, staged: bool) {
    j.queue.retain(|q| q.target != target);
    j.queue.push_back(Queued {
        target,
        serial: j.serial,
        staged,
    });
}

pub(super) fn retire(j: &mut Join, user: UserId, key: Arc<str>) {
    if j.retired.len() >= MAX_RETIRED_KEYS {
        j.retired.pop_front();
    }
    j.retired.push_back((user, key));
}

/// Keeps the lowest ids, so the holder is still derived correctly.
pub(super) fn cap_roster(roster: &mut BTreeSet<UserId>) {
    while roster.len() > MAX_PEERS {
        roster.pop_last();
    }
}
