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
mod join;
mod offers;
mod room_key;
mod roster;
mod slots;
mod trust;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use owncord_crypto::{CryptoError, EphemeralKey, Epoch, IdentityKey, KeySlot, Placement, RoomKey};
use owncord_proto::UserId;
use owncord_voice_api::{
    CallSecurity, E2eeFailure, KeyRole, OutboundSignal, PeerAnnounce, PeerOffer, PeerSecurity,
    PinBook,
};
use zeroize::Zeroizing;

use join::{
    Join, Peer, Room, Wait, cap_roster, digest, enqueue, lowest_id, replaced_or_new, retire,
    stand_down,
};
use slots::Slots;

/// Most peers tracked: the server's room limit.
pub const MAX_PEERS: usize = 200;
/// Most retired peer keys remembered against announce replay.
pub const MAX_RETIRED_KEYS: usize = 1024;
/// Most room keys of one join kept by digest.
pub const MAX_MADE_KEYS: usize = 1024;
/// Interval between the holder's periodic rotations.
pub const ROTATION_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// A member that had no new key for this long announces again.
pub const KEY_STALE_AFTER: Duration = Duration::from_secs(6 * 60);
/// How long a staged key is received with before this client sends with it.
pub const KEY_SWITCH_DELAY: Duration = Duration::from_secs(2);
/// A member's first wait for the holder's offer, before it announces again.
pub const FIRST_OFFER_WAIT: Duration = Duration::from_secs(10);
/// The second wait; when it ends without a key the call fails closed.
pub const RETRY_OFFER_WAIT: Duration = Duration::from_secs(5);
/// After a resume, how long a member waits for its key to be confirmed by a
/// fresh offer before it announces once more.
pub const RESUME_CONFIRM_WAIT: Duration = Duration::from_secs(5);
/// Offers sent per [`OFFER_WINDOW`], under the server's 64 per second.
pub const OFFER_BUDGET: usize = 60;
/// The pacing window for [`OFFER_BUDGET`].
pub const OFFER_WINDOW: Duration = Duration::from_millis(1_100);

/// Where ephemeral and room keys come from; tests substitute their own.
pub trait KeySource {
    /// A new per-join ECDH key.
    fn ephemeral(&mut self) -> Result<EphemeralKey, CryptoError>;
    /// A new room key.
    fn room_key(&mut self) -> Result<RoomKey, CryptoError>;
}

/// The system random source.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemKeys;

impl KeySource for SystemKeys {
    fn ephemeral(&mut self) -> Result<EphemeralKey, CryptoError> {
        EphemeralKey::generate()
    }

    fn room_key(&mut self) -> Result<RoomKey, CryptoError> {
        RoomKey::generate()
    }
}

/// The bytes the key provider gets for a room key (UTF-8 of its base64
/// text), wiped on drop and never printed.
pub struct FrameKey(Zeroizing<Vec<u8>>);

impl FrameKey {
    /// The key bytes, for the key provider only.
    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for FrameKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FrameKey([redacted])")
    }
}

/// What happened, in the order the engine learned it.
#[derive(Debug, Clone)]
pub enum Input {
    /// This client started a join attempt: a fresh ephemeral key, all
    /// per-call state reset. `role` is `voice_token.is_key_holder`.
    JoinStarted {
        /// The initial role.
        role: KeyRole,
    },
    /// The server socket resumed while the call is held here.
    Resumed,
    /// A participant joined or changed state.
    PeerJoined(UserId),
    /// A participant left.
    PeerLeft(UserId),
    /// The full set of participants (this user may be in it).
    Roster(Vec<UserId>),
    /// A resync: the participants, their latest announces, and whether
    /// signals were lost.
    Resync {
        /// Everyone in the call.
        roster: Vec<UserId>,
        /// Their latest announces.
        announces: Vec<PeerAnnounce>,
        /// Signals may have been dropped.
        lost: bool,
    },
    /// A peer's announce.
    Announce(PeerAnnounce),
    /// A wrapped room key for this client.
    Offer(PeerOffer),
    /// The user changed `user`'s pins: check that peer's announce again.
    PinsChanged(UserId),
    /// Timers due at the instant given with it.
    Tick,
    /// The call ended: forget every key.
    Ended,
}

/// What the engine must do, in order.
#[derive(Debug)]
pub enum Action {
    /// Send a frame on the server socket.
    Send(OutboundSignal),
    /// Put a key in `slot`; with `send`, also send with that slot from now.
    SetKey {
        /// The slot (0 or 1 by type).
        slot: KeySlot,
        /// The key bytes.
        material: FrameKey,
        /// Send with it at once (else received with only).
        send: bool,
    },
    /// Send with the key already in this slot.
    SendWith(KeySlot),
    /// Drop every key from the key provider.
    ClearKeys,
    /// The first room key of this join is in place: media may flow.
    Secured,
    /// A peer's standing changed.
    Peer(PeerSecurity),
    /// A peer that had a standing left; it has none until it is checked
    /// again.
    PeerGone(UserId),
    /// An offer was refused (diagnostics only; the call goes on).
    Refused {
        /// The claimed sender.
        #[expect(dead_code, reason = "diagnostics: only Debug shows it")]
        from: UserId,
        /// Why.
        why: E2eeFailure,
    },
    /// The call cannot be secured: the engine leaves (E2E-5).
    Failed(E2eeFailure),
}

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
        let pacing = (!j.queue.is_empty() && j.sent.len() >= OFFER_BUDGET)
            .then(|| j.sent.front().map(|t| *t + OFFER_WINDOW))
            .flatten();
        [
            j.rotation_due,
            j.slots.switch_due(),
            j.wait.map(|w| w.due),
            j.confirm.map(|(due, _)| due),
            j.stale_at.filter(|_| j.role == KeyRole::Member),
            pacing,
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
        out
    }

    fn joined_input(&mut self, now: Instant, input: Input, out: &mut Vec<Action>) {
        match input {
            Input::Resumed => self.resumed(now, out),
            Input::PeerJoined(user) => {
                if user != self.me {
                    self.with_join(|j| {
                        j.roster.insert(user);
                        cap_roster(&mut j.roster);
                    });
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
        let Ok(ephemeral) = self.keys.ephemeral() else {
            return self.fail(E2eeFailure::NoRoomKey, out);
        };
        let Ok(signature) = self.identity.sign_announce(self.me, ephemeral.public()) else {
            return self.fail(E2eeFailure::BadFormat, out);
        };
        let announce = OutboundSignal::Announce {
            public_key: Arc::from(ephemeral.public().to_base64()),
            signature: Arc::from(signature.to_base64()),
            identity_public_key: Arc::from(self.identity.public().to_base64()),
            video_decode: self.video_decode.clone(),
            key_slots: true,
            bound_offers: true,
        };
        self.join = Some(Join {
            ephemeral,
            announce,
            role,
            snapshot_seen: false,
            roster: BTreeSet::new(),
            announces: BTreeMap::new(),
            trust: BTreeMap::new(),
            peers: BTreeMap::new(),
            retired: VecDeque::new(),
            made: VecDeque::new(),
            room: None,
            serial: 0,
            epoch: Epoch::ZERO,
            slots: Slots::new(),
            queue: VecDeque::new(),
            sent: VecDeque::new(),
            rotation_due: None,
            rotated_at: None,
            wait: None,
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
        } else if let Some(room) = &j.room {
            j.confirm = Some((now + RESUME_CONFIRM_WAIT, room.serial));
        }
    }

    // ── Timers ──────────────────────────────────────────────────────────────

    fn tick(&mut self, now: Instant, out: &mut Vec<Action>) {
        let Some(j) = self.join.as_mut() else { return };
        j.slots.tick(now, out);
        if let Some((due, serial)) = j.confirm
            && due <= now
        {
            j.confirm = None;
            let unconfirmed = j.role == KeyRole::Member
                && j.room.as_ref().is_some_and(|room| room.serial == serial);
            if unconfirmed {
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
            if wait.retried {
                return self.fail(E2eeFailure::NoRoomKey, out);
            }
            self.send_announce(out);
            self.with_join(|j| {
                j.wait = Some(Wait {
                    due: now + RETRY_OFFER_WAIT,
                    retried: true,
                });
            });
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
}

#[cfg(test)]
mod tests;
