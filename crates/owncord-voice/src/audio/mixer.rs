//! Playout: one wait-free ring per remote audio track, mixed with each
//! peer's gain into the output device.
//!
//! Ported from J3vb/OwnCord `Client/src-tauri/src/native_voice/playout.rs`
//! (AGPL-3.0): the same prime, cap, drop-oldest and backlog-trim rules and
//! the same front-pair mix. The current client's per-track `VecDeque`
//! queues behind one mutex became `rtrb` rings here (section 3.1): the
//! track reader writes its ring, the output callback reads it, and peers,
//! gains and deafen reach the callback on a command ring. The callback
//! never allocates or frees: a ring it lets go goes back to the control
//! side on a return ring to be dropped there.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, TryLockError};

use owncord_proto::UserId;
use rtrb::{Consumer, Producer, RingBuffer};

use super::frames::{MAX_QUEUED, PEER_RING, PLAYED_RING, PRIME, TRIM_AFTER, to_i16};

/// The most remote audio tracks mixed at once (the E2EE machine's peer
/// bound). A track past it is not played.
pub const MAX_LANES: usize = 200;

/// Capacity of the command ring to the output callback.
const COMMANDS: usize = 512;

/// One remote track's place in the mixer, named by the control side.
pub type PeerKey = u64;

/// What the control side tells the output callback.
pub(crate) enum MixCmd {
    /// A new track: its ring and its peer's gain.
    Add {
        key: PeerKey,
        user: Option<UserId>,
        gain: f32,
        ring: Consumer<i16>,
    },
    /// The track ended.
    Remove(PeerKey),
    /// A peer's gain (applies to each of its tracks).
    Gain { user: UserId, gain: f32 },
    /// The gain of everything played.
    Master(f32),
    /// Deafen: play nothing, keep the rings empty.
    Deafen(bool),
}

/// The writing end of one peer's ring, held by its track reader.
#[derive(Debug)]
pub struct PeerFeed {
    key: PeerKey,
    ring: Producer<i16>,
}

/// The reading end of a feed made by [`PeerFeed::tap`]: what the engine
/// decoded for one remote track, taken off the ring by a test instead of
/// the output callback (the interop test's synthetic playout).
#[cfg(feature = "test-support")]
#[derive(Debug)]
pub struct PeerTap {
    ring: Consumer<i16>,
}

#[cfg(feature = "test-support")]
impl PeerTap {
    /// Moves everything queued onto `out`; returns how many samples.
    pub fn drain(&mut self, out: &mut Vec<i16>) -> usize {
        let queued = self.ring.slots();
        match self.ring.read_chunk(queued) {
            Ok(chunk) => {
                let (a, b) = chunk.as_slices();
                out.extend_from_slice(a);
                out.extend_from_slice(b);
                chunk.commit_all();
                queued
            }
            Err(_) => 0,
        }
    }
}

impl PeerFeed {
    /// A feed read by the caller, not by a mixer (test support: a
    /// synthetic playout that records what the engine decoded).
    #[cfg(feature = "test-support")]
    pub fn tap(key: PeerKey) -> (Self, PeerTap) {
        let (ring, consumer) = RingBuffer::new(PEER_RING);
        (Self { key, ring }, PeerTap { ring: consumer })
    }

    /// The track's key, for [`super::AudioIo::remove_peer`].
    pub fn key(&self) -> PeerKey {
        self.key
    }

    /// Queues decoded 48 kHz mono samples; returns how many did not fit
    /// (dropped: no device is draining the ring).
    pub fn push(&mut self, pcm: &[i16]) -> usize {
        let (_, rest) = self.ring.push_partial_slice(pcm);
        rest.len()
    }
}

struct Lane {
    key: PeerKey,
    user: Option<UserId>,
    gain: f32,
    ring: Consumer<i16>,
    primed: bool,
    /// Frames pulled in a row with the ring left above the trim bound.
    over: usize,
}

impl Lane {
    fn discard(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        if let Ok(chunk) = self.ring.read_chunk(n.min(self.ring.slots())) {
            chunk.commit_all();
        }
    }

    /// Adds up to `frames` of this lane into `out` (`channels` wide).
    fn pull(&mut self, out: &mut [f32], channels: usize, frames: usize, deafened: bool) {
        let queued = self.ring.slots();
        if deafened {
            self.discard(queued);
            self.primed = false;
            self.over = 0;
            return;
        }
        if queued > MAX_QUEUED {
            self.discard(queued - PRIME);
        }
        let queued = self.ring.slots();
        if !self.primed {
            if queued < PRIME {
                return;
            }
            self.primed = true;
        }
        let n = frames.min(queued);
        if let Ok(chunk) = self.ring.read_chunk(n) {
            let gain = self.gain / 32768.0;
            if gain > 0.0 {
                let (a, b) = chunk.as_slices();
                for (frame, s) in out.chunks_exact_mut(channels).zip(a.iter().chain(b)) {
                    let v = f32::from(*s) * gain;
                    match frame {
                        [o] => *o += v,
                        [l, r, ..] => {
                            *l += v;
                            *r += v;
                        }
                        [] => {}
                    }
                }
            }
            chunk.commit_all();
        }
        if n < frames {
            self.primed = false;
        }
        let left = self.ring.slots();
        if left > PRIME + frames {
            self.over += frames;
            if self.over >= TRIM_AFTER {
                self.discard(left - PRIME);
                self.over = 0;
            }
        } else {
            self.over = 0;
        }
    }
}

/// The output callback's side. Lives in [`SharedMixer`].
pub(crate) struct Mixer {
    commands: Consumer<MixCmd>,
    spent: Producer<Consumer<i16>>,
    lanes: Vec<Option<Lane>>,
    master: f32,
    deafened: bool,
    /// Where what is played goes, for the echo canceller.
    played: Producer<i16>,
}

impl Mixer {
    fn new(
        commands: Consumer<MixCmd>,
        spent: Producer<Consumer<i16>>,
        played: Producer<i16>,
    ) -> Self {
        let mut lanes = Vec::with_capacity(MAX_LANES);
        lanes.resize_with(MAX_LANES, || None);
        Self {
            commands,
            spent,
            lanes,
            master: 1.0,
            deafened: false,
            played,
        }
    }

    /// Hands a ring back to the control side to be freed there. Only when
    /// the return ring is full (never in practice) is it freed here.
    fn retire(&mut self, ring: Consumer<i16>) {
        drop(self.spent.push(ring));
    }

    fn apply(&mut self) {
        while let Ok(cmd) = self.commands.pop() {
            match cmd {
                MixCmd::Add {
                    key,
                    user,
                    gain,
                    ring,
                } => {
                    let lane = Lane {
                        key,
                        user,
                        gain,
                        ring,
                        primed: false,
                        over: 0,
                    };
                    match self.lanes.iter_mut().find(|l| l.is_none()) {
                        Some(free) => *free = Some(lane),
                        None => self.retire(lane.ring),
                    }
                }
                MixCmd::Remove(key) => {
                    let slot = self
                        .lanes
                        .iter_mut()
                        .find(|l| l.as_ref().is_some_and(|l| l.key == key));
                    if let Some(lane) = slot.and_then(Option::take) {
                        self.retire(lane.ring);
                    }
                }
                MixCmd::Gain { user, gain } => {
                    for lane in self.lanes.iter_mut().flatten() {
                        if lane.user == Some(user) {
                            lane.gain = gain;
                        }
                    }
                }
                MixCmd::Master(gain) => self.master = gain,
                MixCmd::Deafen(on) => self.deafened = on,
            }
        }
    }

    /// Fills interleaved `out` (`channels` wide) with the gained sum of
    /// every primed ring. Everything plays on the front pair (channels 0
    /// and 1), mono on both; other channels stay silent.
    pub(crate) fn mix(&mut self, out: &mut [f32], channels: usize) {
        self.apply();
        out.fill(0.0);
        let channels = channels.max(1);
        let frames = out.len() / channels;
        let deafened = self.deafened;
        for lane in self.lanes.iter_mut().flatten() {
            lane.pull(out, channels, frames, deafened);
        }
        let master = self.master;
        out.iter_mut()
            .for_each(|o| *o = (*o * master).clamp(-1.0, 1.0));
        self.note_played(out, channels, frames);
    }

    /// Queues what the device was handed, mixed to mono. What does not fit
    /// (no microphone takes it) is dropped.
    fn note_played(&mut self, out: &[f32], channels: usize, frames: usize) {
        let fits = frames.min(self.played.slots());
        if let Ok(chunk) = self.played.write_chunk_uninit(fits) {
            // The front pair carries the same sound on both channels.
            chunk.fill_from_iter(
                out.chunks_exact(channels)
                    .map(|f| to_i16(f.first().copied().unwrap_or(0.0))),
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn lanes(&self) -> usize {
        self.lanes.iter().flatten().count()
    }
}

/// The mixer every output stream of a call renders from. A replacement
/// stream may run for a moment next to the one it replaces, so the callback
/// takes the mixer with `try_lock` (never waits) and plays silence for that
/// period when the other holds it. Only output callbacks lock it.
pub(crate) struct SharedMixer(Mutex<Mixer>);

impl SharedMixer {
    /// Renders one device period into `out`.
    pub(crate) fn render(&self, out: &mut [f32], channels: usize) {
        match self.0.try_lock() {
            Ok(mut mixer) => mixer.mix(out, channels),
            Err(TryLockError::Poisoned(p)) => p.into_inner().mix(out, channels),
            Err(TryLockError::WouldBlock) => out.fill(0.0),
        }
    }

    #[cfg(test)]
    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut Mixer) -> R) -> R {
        f(&mut self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner))
    }
}

/// The control side: makes rings, keeps the gains, frees spent rings.
/// Called by the engine task only.
pub(crate) struct MixerControl {
    commands: Producer<MixCmd>,
    spent: Consumer<Consumer<i16>>,
    /// Commands the ring had no room for (no output callback drains it while
    /// no device plays), oldest first; sent before anything newer.
    pending: VecDeque<MixCmd>,
    gains: HashMap<UserId, f32>,
    /// The users of the tracks added and not removed: a gain for anyone
    /// else is only kept (volumes saved for a whole server come at once).
    playing: HashMap<PeerKey, UserId>,
    master: f32,
    deafened: bool,
    next: PeerKey,
}

/// A mixer, its control side and what the mixer plays (mono 48 kHz).
pub(crate) fn mixer() -> (SharedMixer, MixerControl, Consumer<i16>) {
    let (commands, cmd_rx) = RingBuffer::new(COMMANDS);
    let (spent_tx, spent) = RingBuffer::new(MAX_LANES + COMMANDS);
    let (played_tx, played) = RingBuffer::new(PLAYED_RING);
    (
        SharedMixer(Mutex::new(Mixer::new(cmd_rx, spent_tx, played_tx))),
        MixerControl {
            commands,
            spent,
            pending: VecDeque::new(),
            gains: HashMap::new(),
            playing: HashMap::new(),
            master: 1.0,
            deafened: false,
            next: 0,
        },
        played,
    )
}

impl MixerControl {
    /// Sends `cmd` after every command still pending. What the ring has no
    /// room for waits in the pending list, which holds each track at most
    /// once and each gain and deafen only at its latest value, so it stays
    /// as small as the call.
    fn send(&mut self, cmd: MixCmd) {
        self.flush();
        if !self.pending.is_empty() {
            self.hold(cmd);
            return;
        }
        if let Err(rtrb::PushError::Full(cmd)) = self.commands.push(cmd) {
            self.hold(cmd);
        }
    }

    /// Sends what is pending, in order, as far as the ring has room.
    pub(crate) fn flush(&mut self) {
        // Frees what the callback let go first, so the return ring has room.
        while self.spent.pop().is_ok() {}
        while let Some(cmd) = self.pending.pop_front() {
            if let Err(rtrb::PushError::Full(cmd)) = self.commands.push(cmd) {
                self.pending.push_front(cmd);
                break;
            }
        }
    }

    /// Commands waiting for room in the ring.
    #[cfg(test)]
    pub(crate) fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Adds `cmd` to the pending list, folding it into what is there: a
    /// newer gain or deafen replaces the older one, and removing a track
    /// whose add is still pending drops both (the ring is freed here).
    fn hold(&mut self, cmd: MixCmd) {
        match &cmd {
            MixCmd::Gain { user, .. } => {
                let user = *user;
                self.pending
                    .retain(|c| !matches!(c, MixCmd::Gain { user: u, .. } if *u == user));
            }
            MixCmd::Master(_) => self.pending.retain(|c| !matches!(c, MixCmd::Master(_))),
            MixCmd::Deafen(_) => self.pending.retain(|c| !matches!(c, MixCmd::Deafen(_))),
            MixCmd::Remove(key) => {
                let key = *key;
                let before = self.pending.len();
                self.pending
                    .retain(|c| !matches!(c, MixCmd::Add { key: k, .. } if *k == key));
                if self.pending.len() != before {
                    return;
                }
            }
            MixCmd::Add { .. } => {}
        }
        self.pending.push_back(cmd);
    }

    /// A ring for a new track of `user` (unknown: played at unity).
    pub(crate) fn add(&mut self, user: Option<UserId>) -> PeerFeed {
        self.next += 1;
        let key = self.next;
        let (producer, ring) = RingBuffer::new(PEER_RING);
        let gain = user
            .and_then(|u| self.gains.get(&u).copied())
            .unwrap_or(1.0);
        if let Some(user) = user {
            self.playing.insert(key, user);
        }
        self.send(MixCmd::Add {
            key,
            user,
            gain,
            ring,
        });
        PeerFeed {
            key,
            ring: producer,
        }
    }

    pub(crate) fn remove(&mut self, key: PeerKey) {
        self.playing.remove(&key);
        self.send(MixCmd::Remove(key));
    }

    /// `user`'s gain (1.0 is unity), kept for the call so a track that
    /// arrives later plays at it.
    pub(crate) fn set_gain(&mut self, user: UserId, gain: f32) {
        let gain = if gain.is_finite() { gain.max(0.0) } else { 1.0 };
        self.gains.insert(user, gain);
        if self.playing.values().any(|u| *u == user) {
            self.send(MixCmd::Gain { user, gain });
        }
    }

    /// The gain of everything played, on top of each peer's own. Kept over
    /// calls.
    pub(crate) fn set_master(&mut self, gain: f32) {
        #[expect(clippy::float_cmp, reason = "the same setting again")]
        if self.master != gain {
            self.master = gain;
            self.send(MixCmd::Master(gain));
        }
    }

    pub(crate) fn set_deafened(&mut self, on: bool) {
        if self.deafened != on {
            self.deafened = on;
            self.send(MixCmd::Deafen(on));
        }
    }

    /// Forgets the call's gains and deafen (the call ended).
    pub(crate) fn reset(&mut self) {
        self.gains.clear();
        self.set_deafened(false);
    }
}
