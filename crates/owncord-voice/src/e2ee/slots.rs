//! The two key slots and the delayed switch to a staged key.
//!
//! Ported from J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/e2eeWorker.ts` (`applyRoomKey`,
//! `scheduleSwitch`, `resetSlots`).

use std::time::Instant;

use owncord_crypto::{KeySlot, Placement};

use super::{Action, FrameKey, KEY_SWITCH_DELAY};

#[derive(Debug)]
pub(crate) struct Slots {
    send: KeySlot,
    pending: Option<(KeySlot, Instant)>,
}

impl Slots {
    pub(crate) fn new() -> Self {
        Self {
            send: KeySlot::Zero,
            pending: None,
        }
    }

    /// The slot this client sends with.
    pub(crate) fn send_slot(&self) -> KeySlot {
        self.send
    }

    pub(crate) fn switch_due(&self) -> Option<Instant> {
        self.pending.map(|(_, due)| due)
    }

    pub(crate) fn install(
        &mut self,
        now: Instant,
        material: FrameKey,
        placement: Placement,
        out: &mut Vec<Action>,
    ) {
        // A key staged into the slot still sent with, while the switch away
        // from it is pending: the sender already switched and rotated again.
        if placement.stage
            && placement.slot == self.send
            && let Some((pending, _)) = self.pending.take()
        {
            out.push(Action::SendWith(pending));
            self.send = pending;
        }
        let stage = placement.stage && placement.slot != self.send;
        self.pending = None;
        out.push(Action::SetKey {
            slot: placement.slot,
            material,
            send: !stage,
        });
        if stage {
            self.pending = Some((placement.slot, now + KEY_SWITCH_DELAY));
        } else {
            self.send = placement.slot;
        }
    }

    pub(crate) fn tick(&mut self, now: Instant, out: &mut Vec<Action>) {
        if let Some((slot, due)) = self.pending
            && due <= now
        {
            self.pending = None;
            self.send = slot;
            out.push(Action::SendWith(slot));
        }
    }
}
