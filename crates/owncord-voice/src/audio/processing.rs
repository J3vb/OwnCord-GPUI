//! How the microphone is processed, as the control side sets it and the
//! sender threads follow it.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use owncord_voice_api::{AudioProcessing, MicLevel, TalkGate};
use rtrb::Consumer;

use super::noise_floor::to_db;

/// A level older than this is of a microphone that no longer runs.
pub(super) const LEVEL_FRESH: Duration = Duration::from_millis(250);

/// How the microphone is processed, shared by the control side (which
/// writes it) and the sender threads (which follow it). No device callback
/// touches it.
pub(crate) struct Processing {
    settings: Mutex<AudioProcessing>,
    /// Moves with every change, so a sender takes the lock only then.
    generation: AtomicU64,
    /// What the output callback played, mono 48 kHz. One capture stream
    /// runs at a time; its sender thread takes this lock.
    played: Mutex<Consumer<i16>>,
    /// The automatic threshold (dBFS, as bits) the last capture stream
    /// learned; the next one starts from it. NaN before the first.
    learned: AtomicU32,
    /// What the microphone last heard, for [`Self::take_level`]. Written by
    /// the sender thread and read by the UI; no device callback takes it.
    pub(super) heard: Mutex<Option<Heard>>,
    /// Push-to-talk: [`TALK_OFF`], [`TALK_HELD`], or from [`TALK_UP`] on
    /// the millisecond of `clock` at which the microphone closes. Read for
    /// every frame.
    talk: AtomicU64,
    /// The user hears themselves ([`Self::set_hears_self`]).
    hears_self: AtomicBool,
    /// Milliseconds since some moment.
    pub(super) clock: Clock,
}

type Clock = Box<dyn Fn() -> u64 + Send + Sync>;

/// Push-to-talk is not in use.
pub(super) const TALK_OFF: u64 = 0;

/// The key is down.
pub(super) const TALK_HELD: u64 = 1;

/// The key is up; the microphone closed long ago.
pub(super) const TALK_UP: u64 = 2;

/// The level of the frames since the last reading.
pub(super) struct Heard {
    level: MicLevel,
    pub(super) at: Instant,
    /// Read since it was written: the next frame starts a new peak.
    read: bool,
}

impl Processing {
    pub(crate) fn new(played: Consumer<i16>) -> Self {
        let start = Instant::now();
        let clock = move || u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        Self::with_clock(played, Box::new(clock))
    }

    pub(super) fn with_clock(played: Consumer<i16>, clock: Clock) -> Self {
        Self {
            settings: Mutex::new(AudioProcessing::default()),
            generation: AtomicU64::new(0),
            played: Mutex::new(played),
            learned: AtomicU32::new(f32::NAN.to_bits()),
            heard: Mutex::new(None),
            talk: AtomicU64::new(TALK_OFF),
            hears_self: AtomicBool::new(false),
            clock,
        }
    }

    /// Applies to the next captured frame. The delay of a release runs from
    /// this call, also while no frame arrives. Only a key that was down has
    /// one: push-to-talk switched on closes the microphone at once.
    pub(crate) fn set_talk(&self, gate: TalkGate) {
        let now = (self.clock)();
        let next = |before| match gate {
            TalkGate::Off => TALK_OFF,
            TalkGate::Held => TALK_HELD,
            TalkGate::Released { delay_ms } => match before {
                TALK_HELD => TALK_UP + now + u64::from(delay_ms),
                TALK_OFF => TALK_UP,
                closes => closes,
            },
        };
        self.talk.update(Ordering::AcqRel, Ordering::Acquire, next);
    }

    pub(super) fn talk(&self) -> u64 {
        match self.talk.load(Ordering::Acquire) {
            TALK_OFF => TALK_OFF,
            _ if self.hears_self() => TALK_HELD,
            talk => talk,
        }
    }

    /// The microphone test: what plays is the user's own voice, which the
    /// echo canceller must not take out, and push-to-talk needs no key.
    pub(super) fn set_hears_self(&self, on: bool) {
        self.hears_self.store(on, Ordering::Release);
    }

    pub(super) fn hears_self(&self) -> bool {
        self.hears_self.load(Ordering::Acquire)
    }

    pub(crate) fn set(&self, settings: AudioProcessing) {
        let mut held = self.settings.lock().unwrap_or_else(PoisonError::into_inner);
        if *held != settings {
            *held = settings;
            self.generation.fetch_add(1, Ordering::Release);
        }
    }

    pub(super) fn get(&self) -> (u64, AudioProcessing) {
        let held = self.settings.lock().unwrap_or_else(PoisonError::into_inner);
        (self.generation.load(Ordering::Acquire), *held)
    }

    /// The settings when they moved past generation `seen`.
    pub(super) fn changed(&self, seen: u64) -> Option<(u64, AudioProcessing)> {
        (self.generation.load(Ordering::Acquire) != seen).then(|| self.get())
    }

    pub(super) fn learned(&self) -> Option<f32> {
        let db = f32::from_bits(self.learned.load(Ordering::Relaxed));
        db.is_finite().then_some(db)
    }

    pub(super) fn learn(&self, db: f32) {
        self.learned.store(db.to_bits(), Ordering::Relaxed);
    }

    /// Takes one frame's level.
    pub(super) fn hear(&self, level: f32, threshold_db: Option<f32>, open: bool) {
        let at = Instant::now();
        let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        let peak = heard
            .as_ref()
            .filter(|h| !h.read && at.duration_since(h.at) < LEVEL_FRESH)
            .map_or(f32::MIN, |h| h.level.level_db);
        *heard = Some(Heard {
            level: MicLevel {
                level_db: to_db(level).max(peak),
                threshold_db,
                open,
            },
            at,
            read: false,
        });
    }

    /// The loudest level since the last call; `None` when no microphone
    /// runs.
    pub(crate) fn take_level(&self) -> Option<MicLevel> {
        let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        let heard = heard.as_mut().filter(|h| h.at.elapsed() < LEVEL_FRESH)?;
        heard.read = true;
        Some(heard.level)
    }

    /// Hands everything played since the last call to `take`.
    pub(super) fn drain_played(&self, mut take: impl FnMut(&[i16])) {
        let mut played = self.played.lock().unwrap_or_else(PoisonError::into_inner);
        let queued = played.slots();
        if let Ok(chunk) = played.read_chunk(queued) {
            let (a, b) = chunk.as_slices();
            take(a);
            take(b);
            chunk.commit_all();
        }
    }
}
