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
use std::sync::{Arc, Mutex, PoisonError, TryLockError};

use owncord_proto::UserId;
use owncord_voice_api::SharedSound;
use rtrb::{Consumer, Producer, RingBuffer};

use super::beside::Beside;
use super::frames::{MAX_QUEUED, MIX_FRAMES, PEER_RING, PLAYED_RING, PRIME, TRIM_AFTER, to_i16};
use super::loudness::{Limiter, gain};
use super::pace::{Level, Pace};

/// The most remote audio tracks mixed at once (the E2EE machine's peer
/// bound). A track past it is not played.
pub const MAX_LANES: usize = 200;

/// Capacity of the command ring to the output callback.
const COMMANDS: usize = 512;

/// One remote track's place in the mixer, named by the control side.
pub type PeerKey = u64;

/// What a remote track carries. Each kind of one person has a volume of its
/// own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sound {
    /// A microphone, mono.
    Voice,
    /// A shared sound, stereo.
    Shared(SharedSound),
}

impl Sound {
    /// Samples per frame of its tracks, interleaved.
    pub const fn channels(self) -> usize {
        match self {
            Self::Voice => 1,
            Self::Shared(_) => 2,
        }
    }
}

/// What the control side tells the output callback.
pub(crate) enum MixCmd {
    /// A new track: its ring and its peer's gain.
    Add {
        key: PeerKey,
        user: Option<UserId>,
        sound: Sound,
        gain: f32,
        ring: Consumer<i16>,
    },
    /// The track ended.
    Remove(PeerKey),
    /// A peer's gain for one kind of sound (applies to each such track).
    Gain {
        user: UserId,
        sound: Sound,
        gain: f32,
    },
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
    channels: usize,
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
    pub fn tap(key: PeerKey, sound: Sound) -> (Self, PeerTap) {
        let channels = sound.channels();
        let (ring, consumer) = RingBuffer::new(PEER_RING * channels);
        let feed = Self {
            key,
            ring,
            channels,
        };
        (feed, PeerTap { ring: consumer })
    }

    /// The track's key, for [`super::AudioIo::remove_peer`].
    pub fn key(&self) -> PeerKey {
        self.key
    }

    /// Queues decoded 48 kHz samples, interleaved in the channels of the
    /// track's [`Sound`]; returns how many did not fit (dropped: no device
    /// is draining the ring). Only whole frames go in, so left and right
    /// never change places.
    pub fn push(&mut self, pcm: &[i16]) -> usize {
        let free = self.ring.slots().min(pcm.len());
        let whole = free - free % self.channels;
        let (fits, _) = pcm.split_at(whole);
        let (_, rest) = self.ring.push_partial_slice(fits);
        pcm.len() - whole + rest.len()
    }
}

struct Lane {
    key: PeerKey,
    user: Option<UserId>,
    sound: Sound,
    gain: f32,
    ring: Consumer<i16>,
    primed: bool,
    level: Level,
    /// Frames pulled in a row with the ring left above the trim bound.
    over: usize,
}

impl Lane {
    /// Whole frames waiting in the ring.
    fn queued(&self) -> usize {
        self.ring.slots() / self.sound.channels()
    }

    /// Drops the oldest `n` frames.
    fn discard(&mut self, n: usize) {
        let n = n.min(self.queued());
        if n == 0 {
            return;
        }
        if let Ok(chunk) = self.ring.read_chunk(n * self.sound.channels()) {
            chunk.commit_all();
        }
    }

    /// Drops the oldest frames but [`PRIME`].
    fn cut_back(&mut self) {
        self.discard(self.queued().saturating_sub(PRIME));
        self.level = Level::new(PRIME);
        self.over = 0;
    }

    /// Adds as much of this lane as stereo `out` takes, or as there is, at
    /// the output volume `master`.
    fn pull(&mut self, out: &mut [f32], master: f32, deafened: bool) {
        let (out, _) = out.as_chunks_mut::<2>();
        let frames = out.len();
        if deafened {
            self.discard(self.queued());
            self.primed = false;
            self.over = 0;
            return;
        }
        if self.queued() > MAX_QUEUED {
            self.cut_back();
        }
        let queued = self.queued();
        if !self.primed {
            if queued < PRIME {
                return;
            }
            self.primed = true;
            self.level = Level::new(queued.saturating_sub(frames));
        }
        let n = frames.min(queued);
        let stereo = self.sound.channels() == 2;
        if let Ok(chunk) = self.ring.read_chunk(n * self.sound.channels()) {
            let gain = gain(self.sound, self.gain, master) / 32768.0;
            if gain > 0.0 {
                let (a, b) = chunk.as_slices();
                let mut samples = a.iter().chain(b).map(|s| f32::from(*s) * gain);
                for [l, r] in out {
                    let Some(left) = samples.next() else {
                        break;
                    };
                    *l += left;
                    *r += if stereo {
                        samples.next().unwrap_or(left)
                    } else {
                        left
                    };
                }
            }
            chunk.commit_all();
        }
        if n < frames {
            self.primed = false;
        }
        let left = self.queued();
        // A backlog over the trim bound says nothing about the clocks.
        self.level.hear(left.min(PRIME + frames), frames);
        if left > PRIME + frames {
            self.over += frames;
            if self.over >= TRIM_AFTER {
                self.cut_back();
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
    pace: Pace,
    limiter: Limiter,
    deafened: bool,
    /// Where what is played goes, for the echo canceller.
    played: Producer<i16>,
    /// What the app plays on other streams, for the echo canceller too.
    beside: Arc<Beside>,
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
            pace: Pace::new(),
            limiter: Limiter::new(),
            deafened: false,
            played,
            beside: Arc::default(),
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
                    sound,
                    gain,
                    ring,
                } => {
                    let lane = Lane {
                        key,
                        user,
                        sound,
                        gain,
                        ring,
                        primed: false,
                        level: Level::new(0),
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
                MixCmd::Gain { user, sound, gain } => {
                    for lane in self.lanes.iter_mut().flatten() {
                        if lane.user == Some(user) && lane.sound == sound {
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
    /// and 1), a mono track on both; other channels stay silent.
    pub(crate) fn mix(&mut self, out: &mut [f32], channels: usize) {
        self.apply();
        out.fill(0.0);
        let channels = channels.max(1);
        let (master, deafened) = (self.master, self.deafened);
        for out in out.chunks_mut(MIX_FRAMES * channels) {
            let lanes = &mut self.lanes;
            let mix = self.pace.render(out.len() / channels, |mix| {
                for lane in lanes.iter_mut().flatten() {
                    lane.pull(mix, master, deafened);
                }
            });
            for (frame, [left, right]) in out.chunks_exact_mut(channels).zip(mix.as_chunks().0) {
                match frame {
                    [o] => *o = f32::midpoint(*left, *right),
                    [l, r, ..] => (*l, *r) = (*left, *right),
                    [] => {}
                }
            }
            let playing = lanes.iter().flatten().filter(|l| l.primed);
            self.pace.follow(playing.map(|l| l.level));
        }
        self.limiter.apply(out, channels);
        self.note_played(out, channels, out.len() / channels);
    }

    /// Queues what the device was handed and what the app plays beside it,
    /// mixed to mono. What does not fit (no microphone takes it) is dropped.
    fn note_played(&mut self, out: &[f32], channels: usize, frames: usize) {
        let mut beside = self.beside.take(frames);
        let fits = frames.min(self.played.slots());
        if let Ok(chunk) = self.played.write_chunk_uninit(fits) {
            chunk.fill_from_iter(out.chunks_exact(channels).zip(&mut beside).map(|(f, b)| {
                to_i16(match f {
                    [l, r, ..] => f32::midpoint(*l, *r) + b,
                    [one] => one + b,
                    [] => 0.0,
                })
            }));
        }
        // The rest is over too.
        beside.for_each(drop);
    }

    #[cfg(test)]
    pub(crate) fn lanes(&self) -> usize {
        self.lanes.iter().flatten().count()
    }

    /// The most frames that wait in one ring.
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> usize {
        let queued = self.lanes.iter().flatten().map(Lane::queued);
        queued.max().unwrap_or(0)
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

    /// The call goes with what the app plays on the streams of `beside`.
    pub(super) fn hear(&self, beside: Arc<Beside>) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).beside = beside;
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
    gains: HashMap<(UserId, Sound), f32>,
    /// Whose sound the tracks added and not removed are: a gain for anyone
    /// else is only kept (volumes saved for a whole server come at once).
    playing: HashMap<PeerKey, (UserId, Sound)>,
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
            MixCmd::Gain { user, sound, .. } => {
                let of = (*user, *sound);
                self.pending.retain(
                    |c| !matches!(c, MixCmd::Gain { user, sound, .. } if (*user, *sound) == of),
                );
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
    pub(crate) fn add(&mut self, user: Option<UserId>, sound: Sound) -> PeerFeed {
        self.next += 1;
        let key = self.next;
        let channels = sound.channels();
        let (producer, ring) = RingBuffer::new(PEER_RING * channels);
        let gain = user
            .and_then(|u| self.gains.get(&(u, sound)).copied())
            .unwrap_or(1.0);
        if let Some(user) = user {
            self.playing.insert(key, (user, sound));
        }
        self.send(MixCmd::Add {
            key,
            user,
            sound,
            gain,
            ring,
        });
        PeerFeed {
            key,
            ring: producer,
            channels,
        }
    }

    pub(crate) fn remove(&mut self, key: PeerKey) {
        self.playing.remove(&key);
        self.send(MixCmd::Remove(key));
    }

    /// The gain of one kind of `user`'s sound (1.0 is unity), kept for the call so a track that
    /// arrives later plays at it.
    pub(crate) fn set_gain(&mut self, user: UserId, sound: Sound, gain: f32) {
        let gain = if gain.is_finite() { gain.max(0.0) } else { 1.0 };
        self.gains.insert((user, sound), gain);
        if self.playing.values().any(|of| *of == (user, sound)) {
            self.send(MixCmd::Gain { user, sound, gain });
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
