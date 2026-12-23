//! Playing a decoded clip (D-156): the output callback reads the clip at
//! 48 kHz, stretching or squeezing it by linear interpolation, and the card
//! steers it through a [`Playhead`] of atomics. The callback never locks or
//! allocates.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use super::Clip;

/// The rate the output runs at.
pub const OUT_RATE: u32 = 48_000;

const NO_SEEK: u64 = u64::MAX;

/// The bits of a [`Jump`] that hold its frame, and the furthest frame there
/// is. The rest number the jump.
const FRAME_BITS: u32 = 48;
const LAST_FRAME: u64 = (1 << FRAME_BITS) - 2;

/// A jump asked for: the frame, and a number that tells it from another one
/// to the same frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Jump(u64);

impl Jump {
    fn new(number: u64, frame: u64) -> Self {
        Self((number << FRAME_BITS) | frame.min(LAST_FRAME))
    }

    /// Where it goes.
    pub(super) fn frame(self) -> u64 {
        self.0 & ((1 << FRAME_BITS) - 1)
    }
}

/// What the card and the output callback share about one clip.
#[derive(Debug)]
pub struct Playhead {
    frames: u64,
    rate: u32,
    /// The frame the callback reached, at the clip's own rate.
    at: AtomicU64,
    /// The [`Jump`] to make, or `NO_SEEK`.
    seek: AtomicU64,
    /// How many jumps were asked for.
    jumps: AtomicU64,
    playing: AtomicBool,
    muted: AtomicBool,
    /// The bits of an `f32`, 0 to 1.
    volume: AtomicU32,
}

impl Playhead {
    /// A stopped playhead at the start of `clip`.
    pub fn new(clip: &Clip) -> Self {
        Self::over(clip.frames(), clip.rate())
    }

    /// A stopped playhead at the start of `frames` at `rate` a second.
    pub(super) fn over(frames: u64, rate: u32) -> Self {
        Self {
            frames: frames.min(LAST_FRAME),
            rate,
            jumps: AtomicU64::new(0),
            at: AtomicU64::new(0),
            seek: AtomicU64::new(NO_SEEK),
            playing: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            volume: AtomicU32::new(1_f32.to_bits()),
        }
    }

    /// The jump the callback did not make yet.
    pub(super) fn jump(&self) -> Option<Jump> {
        let seek = self.seek.load(Ordering::Acquire);
        (seek != NO_SEEK).then_some(Jump(seek))
    }

    /// The frame playback is at, or is about to jump to.
    pub(super) fn place(&self) -> u64 {
        self.jump()
            .map_or_else(|| self.at.load(Ordering::Acquire), Jump::frame)
    }

    fn jump_to(&self, frame: u64) {
        let number = self.jumps.fetch_add(1, Ordering::Relaxed);
        let jump = Jump::new(number, frame);
        self.seek.store(jump.0, Ordering::Release);
    }

    /// The callback is at `frame`, by `jump` if there was one. The position
    /// first, then the jump cleared: a card reading between the two sees the
    /// new place either way. A newer jump asked for meanwhile stays.
    pub(super) fn landed(&self, frame: u64, jump: Option<Jump>) {
        self.at.store(frame, Ordering::Release);
        if let Some(Jump(made)) = jump {
            let _ =
                (self.seek).compare_exchange(made, NO_SEEK, Ordering::AcqRel, Ordering::Acquire);
        }
    }

    /// The callback played up to `frame`.
    pub(super) fn reached(&self, frame: u64) {
        self.at.store(frame, Ordering::Release);
    }

    /// The callback reached the end, and pauses there, unless a jump was
    /// asked for while it did.
    pub(super) fn ended(&self) {
        self.at.store(self.frames, Ordering::Release);
        if self.jump().is_none() {
            self.playing.store(false, Ordering::Release);
        }
    }

    /// What makes a 16-bit sample a float one, or silence.
    pub(super) fn gain(&self) -> f32 {
        self.volume() / 32_768.
    }

    /// Where playback is.
    pub fn position(&self) -> Duration {
        let at = self.place();
        Duration::from_secs_f64(at.min(self.frames) as f64 / f64::from(self.rate))
    }

    /// How far along playback is, 0 to 1.
    pub fn fraction(&self) -> f32 {
        let at = self.place();
        if self.frames == 0 {
            return 0.;
        }
        (at.min(self.frames) as f64 / self.frames as f64) as f32
    }

    /// Whether it plays now.
    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Acquire)
    }

    /// Plays from where it is; from the start when it had reached the end.
    pub fn play(&self) {
        if self.place() >= self.frames {
            self.jump_to(0);
        }
        self.playing.store(true, Ordering::Release);
    }

    /// Pauses where it is.
    pub fn pause(&self) {
        self.playing.store(false, Ordering::Release);
    }

    /// Jumps to `fraction` (0 to 1) of the clip.
    pub fn seek_to(&self, fraction: f32) {
        let f = f64::from(fraction.clamp(0., 1.));
        let frame = (self.frames as f64 * f) as u64;
        self.jump_to(frame.min(self.frames));
    }

    /// How loud it plays, 0 to 1; 0 while the sound is off.
    pub fn volume(&self) -> f32 {
        if self.muted.load(Ordering::Acquire) {
            0.
        } else {
            f32::from_bits(self.volume.load(Ordering::Acquire))
        }
    }

    /// Turns the sound off or on.
    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Release);
    }

    /// Sets how loud it plays, 0 to 1.
    pub fn set_volume(&self, volume: f32) {
        self.volume
            .store(volume.clamp(0., 1.).to_bits(), Ordering::Release);
    }
}

/// The output callback for `clip`: fills interleaved f32 `out`, `channels`
/// wide, at [`OUT_RATE`]. Silence while paused; at the end it pauses.
pub fn fill(
    clip: Arc<Clip>,
    head: Arc<Playhead>,
) -> impl FnMut(&mut [f32], usize) + Send + 'static {
    let step = f64::from(clip.rate()) / f64::from(OUT_RATE);
    // A callback made again for the same playhead (the output reopened)
    // goes on from where the last one stopped.
    let mut pos = head.at.load(Ordering::Acquire).min(clip.frames()) as f64;
    move |out: &mut [f32], channels: usize| {
        if let Some(jump) = head.jump() {
            pos = jump.frame() as f64;
            head.landed(jump.frame(), Some(jump));
        }
        if channels == 0 || !head.is_playing() {
            out.fill(0.);
            return;
        }
        let gain = head.gain();
        let src = clip.samples();
        let src_ch = usize::from(clip.channels());
        let frames = clip.frames();
        let mut ended = false;
        for frame in out.chunks_mut(channels) {
            let i = pos as u64;
            if ended || i >= frames {
                ended = true;
                frame.fill(0.);
                continue;
            }
            let t = (pos - i as f64) as f32;
            let i = i as usize;
            let next = if (i as u64) + 1 < frames { i + 1 } else { i };
            let at = |frame: usize| src.get(frame * src_ch..).unwrap_or_default();
            let (a, b) = (at(i), at(next));
            for (c, o) in frame.iter_mut().enumerate() {
                *o = mix(a, b, src_ch, channels, c, t) * gain;
            }
            pos += step;
        }
        if ended {
            head.ended();
        } else {
            head.reached(pos as u64);
        }
    }
}

/// Output channel `c` of `out_ch` from the frames `a` and `b` start with
/// (`t` of the way to `b`): mono goes to the first two, stereo to a mono output is averaged,
/// and channels the clip lacks stay silent.
pub(super) fn mix(a: &[i16], b: &[i16], src_ch: usize, out_ch: usize, c: usize, t: f32) -> f32 {
    let at = |frame: &[i16], ch: usize| frame.get(ch).copied().map_or(0., f32::from);
    let lerp = |ch: usize| at(a, ch) + (at(b, ch) - at(a, ch)) * t;
    if src_ch == 1 {
        if c < 2 { lerp(0) } else { 0. }
    } else if out_ch == 1 {
        (lerp(0) + lerp(1)) / 2.
    } else if c < src_ch {
        lerp(c)
    } else {
        0.
    }
}
