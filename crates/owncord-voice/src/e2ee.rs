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

mod slots;
mod trust;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use owncord_crypto::{
    CryptoError, EphemeralKey, EphemeralPublic, Epoch, IdentityKey, KeySlot, OfferVersion,
    Placement, RoomKey, VerifiedPeer, WrappedOffer,
};
use owncord_proto::UserId;
use owncord_voice_api::{
    CallSecurity, E2eeFailure, KeyRole, OutboundSignal, PeerAnnounce, PeerOffer, PeerSecurity,
    PinBook,
};
use zeroize::Zeroizing;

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
/// After a resume, or after somebody with the key left, how long a member
/// waits for a fresh offer before it announces once more.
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
    /// A room key is in place, the first of this join or the one missed
    /// since [`Action::Unsecured`]: media may flow.
    Secured,
    /// Somebody who has the key left and no new one came: nothing is sent
    /// until it does.
    Unsecured,
    /// A peer's standing changed.
    Peer(PeerSecurity),
    /// A peer that had a standing left; it has none until it is checked
    /// again.
    PeerGone(UserId),
    /// An offer was refused (diagnostics only; the call goes on).
    Refused {
        /// The claimed sender.
        from: UserId,
        /// Why.
        why: E2eeFailure,
    },
    /// The call cannot be secured: the engine leaves (E2E-5).
    Failed(E2eeFailure),
}

struct Peer {
    verified: VerifiedPeer,
    public_key: Arc<str>,
    key_slots: bool,
    bound_offers: bool,
    high_water: Option<Epoch>,
}

struct Room {
    key: RoomKey,
    placement: Placement,
    serial: u64,
}

#[derive(Clone, Copy)]
struct Queued {
    target: UserId,
    serial: u64,
    staged: bool,
}

#[derive(Clone, Copy)]
struct Wait {
    due: Instant,
    retried: bool,
}

/// A member's wait for an offer after the key `serial`.
#[derive(Clone, Copy)]
struct Confirm {
    due: Instant,
    serial: u64,
    /// This wait follows an announce that asked for the key again.
    asked: bool,
}

struct Join {
    ephemeral: EphemeralKey,
    announce: OutboundSignal,
    role: KeyRole,
    snapshot_seen: bool,
    roster: BTreeSet<UserId>,
    announces: BTreeMap<UserId, PeerAnnounce>,
    trust: BTreeMap<UserId, PeerSecurity>,
    peers: BTreeMap<UserId, Peer>,
    retired: VecDeque<(UserId, Arc<str>)>,
    /// Digests of the room keys made in this join.
    made: VecDeque<String>,
    room: Option<Room>,
    serial: u64,
    /// Somebody who has the key in `room` left: a holder makes a new one, a
    /// member stops sending when none comes.
    left: bool,
    epoch: Epoch,
    slots: Slots,
    queue: VecDeque<Queued>,
    sent: VecDeque<Instant>,
    rotation_due: Option<Instant>,
    /// The last rotation as this holder; a next one waits for the switch.
    rotated_at: Option<Instant>,
    wait: Option<Wait>,
    confirm: Option<Confirm>,
    stale_at: Option<Instant>,
    secured: bool,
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
            j.confirm.map(|c| c.due),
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
            left: false,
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

    fn send_announce(&mut self, out: &mut Vec<Action>) {
        if let Some(j) = &self.join {
            out.push(Action::Send(j.announce.clone()));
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
            await_offer(j, now);
        }
    }

    // ── Roster and holder (e2eeLeave.ts) ────────────────────────────────────

    fn snapshot(&mut self, now: Instant, list: Vec<UserId>, out: &mut Vec<Action>) {
        let me = self.me;
        let mut next: BTreeSet<UserId> = list.into_iter().filter(|u| *u != me).collect();
        cap_roster(&mut next);
        let gone: BTreeSet<UserId> = match &self.join {
            Some(j) => j
                .roster
                .iter()
                .chain(j.announces.keys())
                .chain(j.peers.keys())
                .filter(|u| !next.contains(u))
                .copied()
                .collect(),
            None => return,
        };
        let mut had_key = false;
        for user in gone {
            had_key |= self.forget(user, out);
        }
        self.with_join(|j| {
            j.roster = next;
            j.snapshot_seen = true;
        });
        self.derive_role(now, had_key, out);
    }

    /// Drops everything held for a departed peer; true if it held a key.
    fn forget(&mut self, user: UserId, out: &mut Vec<Action>) -> bool {
        let Some(j) = self.join.as_mut() else {
            return false;
        };
        j.announces.remove(&user);
        if j.trust.remove(&user).is_some() {
            out.push(Action::PeerGone(user));
        }
        j.queue.retain(|q| q.target != user);
        match j.peers.remove(&user) {
            Some(peer) => {
                retire(j, user, peer.public_key);
                true
            }
            None => false,
        }
    }

    /// Lowest user id of the roster, the verified announcers and this user
    /// takes the key over (an announce can come before its sender's state);
    /// that needs a full roster. A holder stands down only for a lower id
    /// whose announce verified: the roster also lists members who are away
    /// for the moment, and they hand out no key. A holder whose keyed peer
    /// left rotates (membership forward secrecy); a member then expects a
    /// new key and announces again if none comes.
    fn derive_role(&mut self, now: Instant, keyed_peer_left: bool, out: &mut Vec<Action>) {
        let me = self.me;
        let Some(j) = self.join.as_mut() else { return };
        j.left |= keyed_peer_left;
        match j.role {
            KeyRole::Member if j.snapshot_seen && lowest_id(j, me) == me => {
                j.role = KeyRole::Holder;
                self.rotate(now, out);
            }
            KeyRole::Holder if j.peers.keys().next().is_some_and(|user| *user < me) => {
                stand_down(j, now);
            }
            KeyRole::Holder if keyed_peer_left => self.rotate(now, out),
            KeyRole::Member if keyed_peer_left => await_offer(j, now),
            KeyRole::Member | KeyRole::Holder => {}
        }
    }

    // ── Announces (e2eeAnnounce.ts, e2eePeerState.ts) ───────────────────────

    fn announce(&mut self, now: Instant, mut a: PeerAnnounce, out: &mut Vec<Action>) {
        if a.user == self.me {
            return;
        }
        // Kept in one spelling.
        if let Ok(key) = EphemeralPublic::from_base64(&a.public_key) {
            a.public_key = Arc::from(key.to_base64());
        }
        let Some(j) = self.join.as_mut() else { return };
        if j.retired
            .iter()
            .any(|(u, k)| *u == a.user && **k == *a.public_key)
        {
            return;
        }
        if !j.announces.contains_key(&a.user) && j.announces.len() >= MAX_PEERS {
            return;
        }
        let user = a.user;
        j.announces.insert(user, a);
        self.recheck(now, user, out);
    }

    fn recheck(&mut self, now: Instant, user: UserId, out: &mut Vec<Action>) {
        let me = self.me;
        let Some(j) = self.join.as_mut() else { return };
        let Some(a) = j.announces.get(&user).cloned() else {
            return;
        };
        let checked = trust::check(self.pins.as_ref(), &a);
        let shown = PeerSecurity {
            user,
            trust: checked.trust,
            safety_number: checked.safety_number,
            key: checked.key,
        };
        if j.trust.get(&user) != Some(&shown) {
            j.trust.insert(user, shown.clone());
            out.push(Action::Peer(shown));
        }
        let Some(verified) = checked.peer else {
            // Fail closed: no key goes to or comes from this peer now, and
            // a key it held is rotated away as if it had left.
            j.queue.retain(|q| q.target != user);
            if let Some(peer) = j.peers.remove(&user) {
                retire(j, user, peer.public_key);
                self.derive_role(now, true, out);
            }
            return;
        };
        let replaced = match j.peers.get_mut(&user) {
            Some(peer) if peer.public_key == a.public_key => {
                peer.key_slots = a.key_slots;
                peer.bound_offers |= a.bound_offers;
                None
            }
            Some(peer) => Some(peer.public_key.clone()),
            None => None,
        };
        if let Some(old) = replaced {
            retire(j, user, old);
        }
        if replaced_or_new(j, user, &a) {
            j.peers.insert(
                user,
                Peer {
                    verified,
                    public_key: a.public_key.clone(),
                    key_slots: a.key_slots,
                    bound_offers: a.bound_offers,
                    high_water: None,
                },
            );
        }
        if j.role != KeyRole::Holder {
            return;
        }
        if user < me {
            return self.derive_role(now, false, out);
        }
        let Some(slot) = j.room.as_ref().map(|r| r.placement.slot) else {
            return;
        };
        if !a.key_slots && slot != KeySlot::Zero {
            // An older client only knows slot 0: rotate everyone back to it.
            self.rotate(now, out);
        } else {
            enqueue(j, user, false);
        }
    }

    // ── Offers received (e2eeOffer.ts handleOffer) ──────────────────────────

    fn offer(&mut self, now: Instant, offer: PeerOffer, out: &mut Vec<Action>) {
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
        if peer.high_water.is_some_and(|hw| opened.epoch < hw)
            || j.made.contains(&digest(&opened.room_key))
        {
            out.push(Action::Refused {
                from,
                why: E2eeFailure::EpochRollback,
            });
            return;
        }
        peer.high_water = Some(opened.epoch);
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

    /// A failed offer from the holder while waiting for the first key ends
    /// the wait early.
    fn offer_failed(&mut self, now: Instant, out: &mut Vec<Action>) {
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
            });
        });
    }

    // ── Room key and rotation (e2eeEpoch.ts) ────────────────────────────────

    fn install(&mut self, now: Instant, key: RoomKey, placement: Placement, out: &mut Vec<Action>) {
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
    fn new_room_key(&mut self, now: Instant, placement: Placement, out: &mut Vec<Action>) -> bool {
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
    fn rotate(&mut self, now: Instant, out: &mut Vec<Action>) {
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

    /// No new key came after somebody with the current one left. The second
    /// time sending stops; this client goes on asking.
    fn key_missed(&mut self, now: Instant, wait: Confirm, out: &mut Vec<Action>) {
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

    // ── Offers sent (e2eeOffer.ts sendOfferPaced, distributeRoomKey) ────────

    fn flush_offers(&mut self, now: Instant, out: &mut Vec<Action>) {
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
            // Only to somebody the roster shows; else once it does.
            let shown = j.queue.iter().position(|q| j.roster.contains(&q.target));
            let Some(q) = shown.and_then(|i| j.queue.remove(i)) else {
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

fn replaced_or_new(j: &Join, user: UserId, a: &PeerAnnounce) -> bool {
    j.peers
        .get(&user)
        .is_none_or(|peer| peer.public_key != a.public_key)
}

/// The lowest id of the roster, the verified announcers and `me`.
fn lowest_id(j: &Join, me: UserId) -> UserId {
    [j.roster.first(), j.peers.keys().next(), Some(&me)]
        .into_iter()
        .flatten()
        .min()
        .copied()
        .unwrap_or(me)
}

fn stand_down(j: &mut Join, now: Instant) {
    j.role = KeyRole::Member;
    j.rotation_due = None;
    j.rotated_at = None;
    j.queue.clear();
    if j.left {
        // The key this holder still had to make comes from the next one.
        await_offer(j, now);
    }
}

/// Has a member wait for an offer after the key it has. A wait for one that
/// runs already keeps its time.
fn await_offer(j: &mut Join, now: Instant) {
    let Some(serial) = j.room.as_ref().map(|room| room.serial) else {
        return;
    };
    if j.confirm.is_none_or(|c| c.serial != serial) {
        j.confirm = Some(Confirm {
            due: now + RESUME_CONFIRM_WAIT,
            serial,
            asked: false,
        });
    }
}

/// What is kept of a key to know it again.
fn digest(key: &RoomKey) -> String {
    owncord_crypto::sha256_hex(&key.frame_key_material())
}

fn enqueue(j: &mut Join, target: UserId, staged: bool) {
    j.queue.retain(|q| q.target != target);
    j.queue.push_back(Queued {
        target,
        serial: j.serial,
        staged,
    });
}

fn retire(j: &mut Join, user: UserId, key: Arc<str>) {
    if j.retired.len() >= MAX_RETIRED_KEYS {
        j.retired.pop_front();
    }
    j.retired.push_back((user, key));
}

/// Keeps the lowest ids, so the holder is still derived correctly.
fn cap_roster(roster: &mut BTreeSet<UserId>) {
    while roster.len() > MAX_PEERS {
        roster.pop_last();
    }
}

#[cfg(test)]
mod tests;
