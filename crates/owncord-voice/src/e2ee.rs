//! The E2EE key-holder state machine (section 9.4, D-55).
//!
//! Ported from J3vb/OwnCord (AGPL-3.0) `Client/src/features/voice/`:
//! `livekitE2EE.ts`, `e2eeSetup.ts`, `e2eeAnnounce.ts`, `e2eeOffer.ts`,
//! `e2eeEpoch.ts`, `e2eeLeave.ts`, `e2eeWorker.ts`, `e2eePeerState.ts`,
//! `e2eePinOutcome.ts` and `sessionE2ee.ts`; crypto from
//! `Client/src/lib/net/e2eeCrypto.ts` through `owncord-crypto`.
//!
//! Pure and synchronous: no LiveKit, no I/O, no clock. The engine feeds
//! [`Input`]s with the current instant, carries out the [`Action`]s in order
//! and calls again with [`Input::Tick`] at [`E2eeMachine::next_deadline`].

mod announces;
mod io;
mod join;
mod offers;
mod room_key;
mod roster;
mod slots;
mod trust;
mod waiting;

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use owncord_crypto::{Epoch, IdentityKey, Placement};
use owncord_proto::UserId;
use owncord_voice_api::{CallSecurity, E2eeFailure, KeyRole, PinBook};

pub use io::{Action, FrameKey, Input, KeySource, SystemKeys};
use join::{
    Confirm, Join, Peer, Room, Wait, await_offer, digest, enqueue, keep, list, lowest_id,
    replaced_or_new, retire, stand_down,
};
use slots::Slots;

/// Most peers tracked: the largest limit a server owner can set for a voice
/// room (200 when they set none).
pub const MAX_PEERS: usize = 1_000;
/// Most retired peer keys remembered against announce replay: a few for
/// everybody of a full room.
pub const MAX_RETIRED_KEYS: usize = 5 * MAX_PEERS;
/// Most room keys of one join kept by digest, made and received each.
pub const MAX_KEPT_KEYS: usize = 1024;
/// Interval between the holder's periodic rotations.
pub const ROTATION_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// A member that had no new key for this long announces again.
pub const KEY_STALE_AFTER: Duration = Duration::from_secs(6 * 60);
/// How long a staged key is received with before this client sends with it.
pub const KEY_SWITCH_DELAY: Duration = Duration::from_secs(2);
/// A member's first wait for the holder's offer, before it announces again.
pub const FIRST_OFFER_WAIT: Duration = Duration::from_secs(10);
/// The second wait. When it ends without a key the call fails closed, unless
/// somebody who may have it is listed and does not answer.
pub const RETRY_OFFER_WAIT: Duration = Duration::from_secs(5);
/// How long a member waits for such a silent holder in all. A server notices
/// a dead connection after at most 50 s and keeps its place for 15 s more.
pub const GIVE_UP_AFTER: Duration = Duration::from_secs(75);
/// After a resume, or after somebody with the key left, how long a member
/// waits for a fresh offer before it announces once more.
pub const RESUME_CONFIRM_WAIT: Duration = Duration::from_secs(5);
/// The same wait after a member asked because it was offered a key that had
/// been replaced. It asks for that reason at most once in this time.
pub const REPLACED_KEY_WAIT: Duration = Duration::from_secs(10);
/// Offers sent per [`OFFER_WINDOW`], under the server's 64 per second.
pub const OFFER_BUDGET: usize = 60;
/// The pacing window for [`OFFER_BUDGET`].
pub const OFFER_WINDOW: Duration = Duration::from_millis(1_100);
/// How long the roster shows somebody who comes into a running call before
/// the holder gives them the key: their row is drawn and their join sounded
/// (D-504).
pub const SHOWN_BEFORE_KEY: Duration = Duration::from_millis(500);

/// One call's E2EE key exchange. Every per-call secret lives in here and is
/// wiped when the join ends, fails or the machine is dropped (E2E-4).
pub struct E2eeMachine<K: KeySource = SystemKeys> {
    me: UserId,
    identity: IdentityKey,
    pins: Arc<dyn PinBook>,
    video_decode: Vec<Arc<str>>,
    keys: K,
    join: Option<Join>,
}

impl<K: KeySource> fmt::Debug for E2eeMachine<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("E2eeMachine")
            .field("me", &self.me)
            .field("joined", &self.join.is_some())
            .field("role", &self.role())
            .finish_non_exhaustive()
    }
}

impl<K: KeySource> E2eeMachine<K> {
    /// A machine for `security.me`, announcing `video_decode`. Fails with
    /// `BadFormat` when the identity key does not parse.
    pub fn new(
        security: &CallSecurity,
        video_decode: Vec<Arc<str>>,
        keys: K,
    ) -> Result<Self, E2eeFailure> {
        let identity = IdentityKey::from_pkcs8(security.identity.expose_pkcs8())
            .map_err(|_| E2eeFailure::BadFormat)?;
        Ok(Self {
            me: security.me,
            identity,
            pins: security.pins.clone(),
            video_decode,
            keys,
            join: None,
        })
    }

    /// The current role; `None` outside a join.
    pub fn role(&self) -> Option<KeyRole> {
        self.join.as_ref().map(|j| j.role)
    }

    /// Whether this join has a room key in place.
    #[cfg(test)]
    pub fn is_secured(&self) -> bool {
        self.join.as_ref().is_some_and(|j| j.secured)
    }

    /// When to call again with [`Input::Tick`].
    pub fn next_deadline(&self) -> Option<Instant> {
        let j = self.join.as_ref()?;
        let next_offer = if j.sent.len() < OFFER_BUDGET {
            let from = j.queue.iter().filter_map(|q| j.roster.get(&q.target));
            from.min().copied()
        } else {
            let pacing = j.sent.front().map(|t| *t + OFFER_WINDOW);
            pacing.filter(|_| !j.queue.is_empty())
        };
        [
            j.rotation_due,
            j.slots.switch_due(),
            j.wait.map(|w| w.due),
            j.confirm.map(|c| c.due),
            j.stale_at.filter(|_| j.role == KeyRole::Member),
            next_offer,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Applies one input at `now`.
    pub fn handle(&mut self, now: Instant, input: Input) -> Vec<Action> {
        let mut out = Vec::new();
        match input {
            Input::JoinStarted { role } => self.start(now, role, &mut out),
            Input::Ended => {
                if self.join.take().is_some() {
                    out.push(Action::ClearKeys);
                }
            }
            other => {
                if self.join.is_some() {
                    self.joined_input(now, other, &mut out);
                }
            }
        }
        self.flush_offers(now, &mut out);
        self.tell_awaited(&mut out);
        out
    }

    fn joined_input(&mut self, now: Instant, input: Input, out: &mut Vec<Action>) {
        match input {
            Input::Resumed => self.resumed(now, out),
            Input::PeerJoined(user) => {
                if user != self.me {
                    self.with_join(|j| list(j, user, now));
                    self.derive_role(now, false, out);
                }
            }
            Input::PeerLeft(user) => {
                if user != self.me {
                    let had_key = self.forget(user, out);
                    self.with_join(|j| j.roster.remove(&user));
                    self.derive_role(now, had_key, out);
                }
            }
            Input::Roster(list) => self.snapshot(now, list, out),
            Input::Resync {
                roster,
                announces,
                lost,
            } => {
                self.snapshot(now, roster, out);
                for a in announces {
                    self.announce(now, a, out);
                }
                if lost {
                    self.send_announce(out);
                }
            }
            Input::Announce(a) => self.announce(now, a, out),
            Input::Offer(offer) => self.offer(now, offer, out),
            Input::PinsChanged(user) => self.recheck(now, user, out),
            Input::NotDecrypted(users) => self.not_decrypted(&users, out),
            Input::Tick => self.tick(now, out),
            Input::JoinStarted { .. } | Input::Ended => {}
        }
    }

    fn with_join<R>(&mut self, f: impl FnOnce(&mut Join) -> R) -> Option<R> {
        self.join.as_mut().map(f)
    }

    fn fail(&mut self, why: E2eeFailure, out: &mut Vec<Action>) {
        self.join = None;
        out.push(Action::ClearKeys);
        out.push(Action::Failed(why));
    }

    // ── Join (e2eeSetup.ts setupKeyExchange) ────────────────────────────────

    fn start(&mut self, now: Instant, role: KeyRole, out: &mut Vec<Action>) {
        if self.join.take().is_some() {
            out.push(Action::ClearKeys);
        }
        let (ephemeral, announce) = match self.new_announce() {
            Ok(made) => made,
            Err(why) => return self.fail(why, out),
        };
        self.join = Some(Join {
            ephemeral,
            announce,
            role,
            snapshot_seen: false,
            roster: BTreeMap::new(),
            announces: BTreeMap::new(),
            trust: BTreeMap::new(),
            peers: BTreeMap::new(),
            retired: VecDeque::new(),
            made: VecDeque::new(),
            had: VecDeque::new(),
            room: None,
            serial: 0,
            left: false,
            asked_anew: false,
            asked_at: None,
            epoch: Epoch::ZERO,
            slots: Slots::new(),
            queue: VecDeque::new(),
            sent: VecDeque::new(),
            rotation_due: None,
            rotated_at: None,
            wait: None,
            waits_for: None,
            confirm: None,
            stale_at: None,
            secured: false,
        });
        // Nothing from before this attempt carries over: the roster and the
        // peers' announces come after it.
        if role == KeyRole::Holder {
            // Key first, then the announce: a peer can open an offer only
            // once it holds our announce.
            if !self.new_room_key(now, Placement::LEGACY, out) {
                return;
            }
            self.send_announce(out);
        } else {
            self.send_announce(out);
            self.with_join(|j| {
                j.wait = Some(Wait {
                    since: now,
                    due: now + FIRST_OFFER_WAIT,
                    retried: false,
                });
            });
        }
    }

    // ── Resume (section 9.4; e2eeSetup.ts reannounceForReconnect) ──────────

    fn resumed(&mut self, now: Instant, out: &mut Vec<Action>) {
        self.send_announce(out);
        let serial_before = self.join.as_ref().map(|j| j.serial);
        self.derive_role(now, false, out);
        let Some(j) = self.join.as_mut() else { return };
        if j.role == KeyRole::Holder {
            if Some(j.serial) == serial_before {
                j.queue.clear();
                let targets: Vec<UserId> = j.peers.keys().copied().collect();
                for target in targets {
                    enqueue(j, target, false);
                }
            }
        } else {
            // After a leave the time runs from that, however often this
            // client resumes.
            if !j.left {
                j.confirm = None;
            }
            await_offer(j, now, RESUME_CONFIRM_WAIT);
        }
    }

    // ── Timers ──────────────────────────────────────────────────────────────

    fn tick(&mut self, now: Instant, out: &mut Vec<Action>) {
        let Some(j) = self.join.as_mut() else { return };
        j.slots.tick(now, out);
        if let Some(wait) = j.confirm
            && wait.due <= now
        {
            j.confirm = None;
            let unconfirmed = j.role == KeyRole::Member
                && j.room
                    .as_ref()
                    .is_some_and(|room| room.serial == wait.serial);
            if unconfirmed {
                if j.left {
                    self.key_missed(now, wait, out);
                }
                self.send_announce(out);
            }
        }
        if let Some(j) = &mut self.join
            && j.role == KeyRole::Member
            && j.stale_at.is_some_and(|due| due <= now)
        {
            j.stale_at = Some(now + KEY_STALE_AFTER);
            self.send_announce(out);
        }
        if let Some(wait) = self.join.as_ref().and_then(|j| j.wait)
            && wait.due <= now
        {
            self.offer_missed(now, wait, out);
        }
        if self
            .join
            .as_ref()
            .and_then(|j| j.rotation_due)
            .is_some_and(|due| due <= now)
        {
            self.rotate(now, out);
        }
    }

    /// No new key came after somebody with the current one left. This client
    /// asks for it with a new ephemeral key, which no earlier offer opens
    /// with. The second time sending stops; it goes on asking.
    fn key_missed(&mut self, now: Instant, wait: Confirm, out: &mut Vec<Action>) {
        if self.join.as_ref().is_some_and(|j| !j.asked_anew) {
            self.renew_ephemeral();
        }
        let Some(j) = self.join.as_mut() else { return };
        let next = if wait.asked {
            if std::mem::take(&mut j.secured) {
                out.push(Action::Unsecured);
            }
            FIRST_OFFER_WAIT
        } else {
            RETRY_OFFER_WAIT
        };
        j.confirm = Some(Confirm {
            due: now + next,
            asked: true,
            ..wait
        });
        // This asks as well.
        j.stale_at = Some(now + KEY_STALE_AFTER);
    }

    /// Makes the ephemeral key the next announce asks with. Whatever opens
    /// from here on was sent after this, so any key counts again.
    fn renew_ephemeral(&mut self) {
        let made = self.new_announce().ok();
        if let (Some(j), Some((ephemeral, announce))) = (&mut self.join, made) {
            (j.ephemeral, j.announce) = (ephemeral, announce);
            j.asked_anew = true;
            j.had.drain(..j.had.len().saturating_sub(1));
        }
    }
}

#[cfg(test)]
mod tests;
