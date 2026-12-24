//! The room key: putting one in place, making the next and rotating
//! (`e2eeEpoch.ts`).

use std::time::Instant;

use owncord_crypto::{Placement, RoomKey};
use owncord_proto::UserId;
use owncord_voice_api::{E2eeFailure, KeyRole};

use super::{
    Action, E2eeMachine, FrameKey, KEY_STALE_AFTER, KEY_SWITCH_DELAY, KeySource, MAX_MADE_KEYS,
    ROTATION_INTERVAL, Room, digest, enqueue,
};

impl<K: KeySource> E2eeMachine<K> {
    pub(super) fn install(
        &mut self,
        now: Instant,
        key: RoomKey,
        placement: Placement,
        out: &mut Vec<Action>,
    ) {
        let Some(j) = self.join.as_mut() else { return };
        j.serial += 1;
        // Before there is a key to send with, a new one is used at once.
        let used = Placement {
            stage: placement.stage && j.secured,
            ..placement
        };
        j.slots
            .install(now, FrameKey(key.frame_key_material()), used, out);
        j.room = Some(Room {
            key,
            placement,
            serial: j.serial,
        });
        j.left = false;
        j.wait = None;
        j.stale_at = Some(now + KEY_STALE_AFTER);
        if !j.secured {
            j.secured = true;
            out.push(Action::Secured);
        }
    }

    /// A new room key at the next epoch; false when the call failed.
    pub(super) fn new_room_key(
        &mut self,
        now: Instant,
        placement: Placement,
        out: &mut Vec<Action>,
    ) -> bool {
        let Some(next) = self.join.as_ref().and_then(|j| j.epoch.next()) else {
            self.fail(E2eeFailure::NoRoomKey, out);
            return false;
        };
        let Ok(key) = self.keys.room_key() else {
            self.fail(E2eeFailure::NoRoomKey, out);
            return false;
        };
        self.with_join(|j| {
            j.epoch = next;
            j.rotation_due = Some(now + ROTATION_INTERVAL);
            if j.made.len() >= MAX_MADE_KEYS {
                j.made.pop_front();
            }
            j.made.push_back(digest(&key));
        });
        self.install(now, key, placement, out);
        true
    }

    /// Staged in the free slot when every peer has key slots, else slot 0
    /// at once; then offered to every keyed peer, those still waiting for
    /// the previous key first. A rotation asked for before the last one's
    /// switch is over runs when it is.
    pub(super) fn rotate(&mut self, now: Instant, out: &mut Vec<Action>) {
        let Some(j) = self.join.as_mut() else { return };
        if j.role != KeyRole::Holder {
            return;
        }
        if let Some(free) = j.rotated_at.map(|t| t + KEY_SWITCH_DELAY)
            && now < free
        {
            j.rotation_due = Some(free);
            return;
        }
        let placement = if j.peers.is_empty() || j.peers.values().any(|p| !p.key_slots) {
            Placement::LEGACY
        } else {
            Placement {
                slot: j.slots.send_slot().other(),
                stage: true,
            }
        };
        if !self.new_room_key(now, placement, out) {
            return;
        }
        self.with_join(|j| {
            j.rotated_at = Some(now);
            let waiting: Vec<UserId> = j.queue.drain(..).map(|q| q.target).collect();
            let rest: Vec<UserId> = j
                .peers
                .keys()
                .filter(|u| !waiting.contains(u))
                .copied()
                .collect();
            for target in waiting.into_iter().chain(rest) {
                enqueue(j, target, true);
            }
        });
    }
}
