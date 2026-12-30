//! Offers: the one received with the room key (`e2eeOffer.ts` `handleOffer`)
//! and the paced ones the holder sends (`sendOfferPaced`,
//! `distributeRoomKey`).

use std::sync::Arc;
use std::time::Instant;

use owncord_crypto::{OfferVersion, Placement, WrappedOffer};
use owncord_voice_api::{E2eeFailure, KeyRole, OutboundSignal, PeerOffer};

use super::{
    Action, E2eeMachine, KeySource, OFFER_BUDGET, OFFER_WINDOW, REPLACED_KEY_WAIT,
    RETRY_OFFER_WAIT, Wait, await_offer, digest, keep, lowest_id, stand_down,
};

impl<K: KeySource> E2eeMachine<K> {
    pub(super) fn offer(&mut self, now: Instant, offer: PeerOffer, out: &mut Vec<Action>) {
        let me = self.me;
        let from = offer.from;
        let Some(j) = self.join.as_mut() else { return };
        let Some(peer) = j.peers.get_mut(&from) else {
            out.push(Action::Refused {
                from,
                why: E2eeFailure::UnpinnedKey,
            });
            return;
        };
        if j.role == KeyRole::Holder && from >= me {
            return;
        }
        let min = if peer.bound_offers {
            OfferVersion::V3
        } else {
            OfferVersion::V1
        };
        let wrapped = WrappedOffer {
            encrypted_key: offer.encrypted_key.to_string(),
            iv: offer.iv.to_string(),
        };
        let opened = match j.ephemeral.unwrap(&peer.verified, me, &wrapped, min) {
            Ok(opened) => opened,
            Err(_) => {
                out.push(Action::Refused {
                    from,
                    why: E2eeFailure::BadFormat,
                });
                // Only the holder's own offer bears on the wait for its key.
                if lowest_id(j, me) == from {
                    self.offer_failed(now, out);
                }
                return;
            }
        };
        let key = digest(&opened.room_key);
        let has_it = j.room.as_ref().is_some_and(|room| digest(&room.key) == key);
        // No holder goes back in its own keys, nor gives out one made here.
        let old = peer.high_water.is_some_and(|hw| opened.epoch < hw) || j.made.contains(&key);
        if old || (!has_it && j.had.contains(&key)) {
            out.push(Action::Refused {
                from,
                why: E2eeFailure::EpochRollback,
            });
            if !old {
                self.ask_after_replaced(now, out);
            }
            return;
        }
        peer.high_water = Some(opened.epoch);
        // After a leave the key this member has counts again only when the
        // holder says so now: an offer of it may be from before the leave.
        if j.left && !j.asked_anew && has_it {
            return;
        }
        if !j.had.contains(&key) {
            keep(&mut j.had, key);
        }
        let placement = if j.room.is_none() {
            Placement {
                slot: opened.placement.slot,
                stage: false,
            }
        } else {
            opened.placement
        };
        if j.role == KeyRole::Holder {
            stand_down(j, now);
        }
        self.install(now, opened.room_key, placement, out);
    }

    /// Somebody offers a key that another one came after here. That is an
    /// offer from before, or a holder that was away for a moment and goes on
    /// with its key: only the answer to a new ephemeral key tells. Whoever
    /// sent it is asked, not only the lowest id, which may be away itself.
    fn ask_after_replaced(&mut self, now: Instant, out: &mut Vec<Action>) {
        let asked = self.join.as_ref().and_then(|j| j.asked_at);
        if asked.is_none_or(|at| now >= at + REPLACED_KEY_WAIT) {
            self.renew_ephemeral();
            self.send_announce(out);
            self.with_join(|j| j.asked_at = Some(now));
        }
        self.with_join(|j| await_offer(j, now, REPLACED_KEY_WAIT));
    }

    /// A failed offer from the holder while waiting for the first key ends
    /// the wait early.
    pub(super) fn offer_failed(&mut self, now: Instant, out: &mut Vec<Action>) {
        let Some(wait) = self.join.as_ref().and_then(|j| j.wait) else {
            return;
        };
        if wait.retried {
            return self.fail(E2eeFailure::NoRoomKey, out);
        }
        self.send_announce(out);
        self.with_join(|j| {
            j.wait = Some(Wait {
                due: now + RETRY_OFFER_WAIT,
                retried: true,
                ..wait
            });
        });
    }

    pub(super) fn flush_offers(&mut self, now: Instant, out: &mut Vec<Action>) {
        let me = self.me;
        let Some(j) = self.join.as_mut() else { return };
        while j
            .sent
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= OFFER_WINDOW)
        {
            j.sent.pop_front();
        }
        while j.sent.len() < OFFER_BUDGET {
            // Only to somebody the roster shows, once their time has come.
            let from = |user| j.roster.get(user).copied();
            let due = (j.queue.iter()).position(|q| from(&q.target).is_some_and(|at| at <= now));
            let Some(q) = due.and_then(|i| j.queue.remove(i)) else {
                break;
            };
            if j.role != KeyRole::Holder {
                continue;
            }
            let (Some(room), Some(peer)) = (&j.room, j.peers.get(&q.target)) else {
                continue;
            };
            if room.serial != q.serial {
                continue;
            }
            let placement = if !peer.key_slots {
                Placement::LEGACY
            } else if q.staged {
                room.placement
            } else {
                Placement {
                    slot: room.placement.slot,
                    stage: false,
                }
            };
            let version = OfferVersion::for_peer(peer.key_slots, peer.bound_offers);
            let Ok(w) =
                j.ephemeral
                    .wrap(&peer.verified, me, &room.key, j.epoch, version, placement)
            else {
                continue;
            };
            out.push(Action::Send(OutboundSignal::Offer {
                target: q.target,
                encrypted_key: Arc::from(w.encrypted_key),
                iv: Arc::from(w.iv),
            }));
            j.sent.push_back(now);
        }
    }
}
