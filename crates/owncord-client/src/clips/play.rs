//! Playing a decoded clip (D-156): the output callback reads the clip at
//! 48 kHz, stretching or squeezing it by linear interpolation, and the card
//! steers it through a [`Playhead`] of atomics. The callback never locks or
//! allocates.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use super::Clip;

/// The rate the output runs at.
pub const OUT_RATE: u32 = 48_000;

const NO_SEEK: u64 = u64::MAX;

/// What the card and the output callback share about one clip.
#[derive(Debug)]
pub struct Playhead {
    frames: u64,
    rate: u32,
    /// The frame the callback reached, at the clip's own rate.
    at: AtomicU64,
    /// A frame to jump to, or `NO_SEEK`.
    seek: AtomicU64,
    playing: AtomicBool,
    muted: AtomicBool,
}

impl Playhead {
    /// A stopped playhead at the start of `clip`.
    pub fn new(clip: &Clip) -> Self {
        Self {
            frames: clip.frames(),
            rate: clip.rate(),
            at: AtomicU64::new(0),
            seek: AtomicU64::new(NO_SEEK),
            playing: AtomicBool::new(false),
            muted: AtomicBool::new(false),
        }
    }

    /// Where playback is.
    pub fn position(&self) -> Duration {
        let at = match self.seek.load(Ordering::Acquire) {
            NO_SEEK => self.at.load(Ordering::Acquire),
            pending => pending,
        };
        Duration::from_secs_f64(at.min(self.frames) as f64 / f64::from(self.rate))
    }

    /// How far along playback is, 0 to 1.
    pub fn fraction(&self) -> f32 {
        let at = match self.seek.load(Ordering::Acquire) {
            NO_SEEK => self.at.load(Ordering::Acquire),
            pending => pending,
        };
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
        let at = match self.seek.load(Ordering::Acquire) {
            NO_SEEK => self.at.load(Ordering::Acquire),
            pending => pending,
        };
        if at >= self.frames {
            self.seek.store(0, Ordering::Release);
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
        self.seek.store(frame.min(self.frames), Ordering::Release);
    }

    /// Whether the sound is off.
    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Acquire)
    }

    /// Turns the sound off or on.
    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Release);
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
        let sought = head.seek.load(Ordering::Acquire);
        if sought != NO_SEEK {
            pos = sought as f64;
            // The position first, then the seek cleared: a card reading
            // between the two sees the new place either way. A newer seek
            // stored meanwhile stays for the next call.
            head.at.store(sought, Ordering::Release);
            let _ =
                head.seek
                    .compare_exchange(sought, NO_SEEK, Ordering::AcqRel, Ordering::Acquire);
        }
        if channels == 0 || !head.playing.load(Ordering::Acquire) {
            out.fill(0.);
            return;
        }
        let gain = if head.muted.load(Ordering::Acquire) {
            0.
        } else {
            1. / 32_768.
        };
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
            for (c, o) in frame.iter_mut().enumerate() {
                *o = mix(src, src_ch, channels, c, i, next, t) * gain;
            }
            pos += step;
        }
        if ended {
            head.at.store(frames, Ordering::Release);
            // A seek the card stored while this call ran plays on from
            // there rather than pausing at the end.
            if head.seek.load(Ordering::Acquire) == NO_SEEK {
                head.playing.store(false, Ordering::Release);
            }
        } else {
            head.at.store(pos as u64, Ordering::Release);
        }
    }
}

/// Output channel `c` of `out_ch` from frames `a` and `b` (`t` of the way to
/// `b`): mono goes to the first two, stereo to a mono output is averaged,
/// and channels the clip lacks stay silent.
fn mix(src: &[i16], src_ch: usize, out_ch: usize, c: usize, a: usize, b: usize, t: f32) -> f32 {
    let at = |frame: usize, ch: usize| -> f32 {
        src.get(frame * src_ch + ch).copied().map_or(0., f32::from)
    };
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
