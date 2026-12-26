//! What one join attempt holds (its peers, its room key, what is still
//! queued or waited for) and the small rules over it.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use owncord_crypto::{EphemeralKey, Epoch, Placement, RoomKey, VerifiedPeer};
use owncord_proto::UserId;
use owncord_voice_api::{KeyRole, OutboundSignal, PeerAnnounce, PeerSecurity};

use super::slots::Slots;
use super::{MAX_KEPT_KEYS, MAX_PEERS, MAX_RETIRED_KEYS, RESUME_CONFIRM_WAIT, SHOWN_BEFORE_KEY};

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
    pub(super) since: Instant,
    pub(super) due: Instant,
    pub(super) retried: bool,
}

/// A member's wait for an offer after the key `serial`.
#[derive(Clone, Copy)]
pub(super) struct Confirm {
    pub(super) due: Instant,
    pub(super) serial: u64,
    /// This wait follows an announce that asked for the key again.
    pub(super) asked: bool,
}

pub(super) struct Join {
    pub(super) ephemeral: EphemeralKey,
    pub(super) announce: OutboundSignal,
    pub(super) role: KeyRole,
    pub(super) snapshot_seen: bool,
    /// The others in the call, each with the time from which the key may go
    /// to them.
    pub(super) roster: BTreeMap<UserId, Instant>,
    pub(super) announces: BTreeMap<UserId, PeerAnnounce>,
    pub(super) trust: BTreeMap<UserId, PeerSecurity>,
    pub(super) peers: BTreeMap<UserId, Peer>,
    pub(super) retired: VecDeque<(UserId, Arc<str>)>,
    /// Digests of the room keys made in this join.
    pub(super) made: VecDeque<String>,
    /// Digests of the room keys that came for `ephemeral`, the last one last.
    pub(super) had: VecDeque<String>,
    pub(super) room: Option<Room>,
    pub(super) serial: u64,
    /// Somebody who has the key in `room` left: a holder makes a new one, a
    /// member stops sending when none comes.
    pub(super) left: bool,
    /// `ephemeral` was made after that, so only an answer to it opens.
    pub(super) asked_anew: bool,
    /// When this member last asked because it was offered a replaced key.
    pub(super) asked_at: Option<Instant>,
    pub(super) epoch: Epoch,
    pub(super) slots: Slots,
    pub(super) queue: VecDeque<Queued>,
    pub(super) sent: VecDeque<Instant>,
    pub(super) rotation_due: Option<Instant>,
    /// The last rotation as this holder; a next one waits for the switch.
    pub(super) rotated_at: Option<Instant>,
    pub(super) wait: Option<Wait>,
    /// Whose key it is said to wait for.
    pub(super) waits_for: Option<UserId>,
    pub(super) confirm: Option<Confirm>,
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
    [j.roster.keys().next(), j.peers.keys().next(), Some(&me)]
        .into_iter()
        .flatten()
        .min()
        .copied()
        .unwrap_or(me)
}

pub(super) fn stand_down(j: &mut Join, now: Instant) {
    j.role = KeyRole::Member;
    j.rotation_due = None;
    j.rotated_at = None;
    j.queue.clear();
    if j.left {
        // The key this holder still had to make comes from the next one.
        await_offer(j, now, RESUME_CONFIRM_WAIT);
    }
}

/// Has a member wait for an offer after the key it has. A wait for one that
/// runs already keeps its time, unless this one is over before it.
pub(super) fn await_offer(j: &mut Join, now: Instant, wait: Duration) {
    let Some(serial) = j.room.as_ref().map(|room| room.serial) else {
        return;
    };
    let due = now + wait;
    match &mut j.confirm {
        Some(runs) if runs.serial == serial => {
            if !runs.asked {
                runs.due = runs.due.min(due);
            }
        }
        confirm => {
            *confirm = Some(Confirm {
                due,
                serial,
                asked: false,
            });
        }
    }
}

/// What is kept of a key to know it again.
pub(super) fn digest(key: &RoomKey) -> String {
    owncord_crypto::sha256_hex(&key.frame_key_material())
}

/// Adds to the digests kept in [`Join::made`] or [`Join::had`].
pub(super) fn keep(digests: &mut VecDeque<String>, digest: String) {
    if digests.len() >= MAX_KEPT_KEYS {
        digests.pop_front();
    }
    digests.push_back(digest);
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

/// Lists `user` at `now`. Who is there when this user joins may have the key
/// at once, who comes later once the roster showed them for a moment.
pub(super) fn list(j: &mut Join, user: UserId, now: Instant) {
    let from = if j.snapshot_seen {
        now + SHOWN_BEFORE_KEY
    } else {
        now
    };
    j.roster.entry(user).or_insert(from);
    // Keeps the lowest ids, so the holder is still derived correctly.
    while j.roster.len() > MAX_PEERS {
        j.roster.pop_last();
    }
}
