//! What a share that the graphics card encodes is asked for next: its rate,
//! its size, its pictures a second and its keyframes (`docs/architecture/screen-share.md`
//! section 5). For its own encoders libwebrtc decides this; for ready-made
//! video it only says how much fits and that somebody needs a keyframe.
//!
//! Pure: time is passed in.

mod keys;

use std::time::Duration;

use owncord_platform::screen::{Shape, Size};
use owncord_voice_api::ShareMode;
use tokio::time::Instant;

use keys::Keys;

/// Between two rises of the rate.
const RISE_GAP: Duration = Duration::from_secs(1);

/// The estimate of the connection still climbs for so long.
const SETTLES: Duration = Duration::from_secs(5);
/// Too little bandwidth for so long is a step down.
const POOR_FOR: Duration = Duration::from_secs(2);
/// A card too slow for so long is one too.
const SLOW_FOR: Duration = Duration::from_secs(3);
/// Room for so long is a step up. Twice as long each time the last step up
/// did not hold, up to [`ROOM_MOST`].
const ROOM_FOR: Duration = Duration::from_secs(10);
/// Room for so long is another one while the one before it holds: the
/// connection is back.
const ROOM_NEXT: Duration = Duration::from_secs(3);
const ROOM_MOST: Duration = Duration::from_secs(300);

/// The least rate asked of an encoder, in bit/s.
const LEAST: u32 = 100_000;

/// The pixels of the largest picture a card encodes, which is what no limit
/// stands for.
const LARGEST: u64 = 3840 * 2160;

/// A picture of so many pixels gets the whole rate of its quality; a smaller
/// one less.
const FULL_RATE_FROM: u64 = 1920 * 1080;

/// What the user and the server allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub(crate) mode: ShareMode,
    /// The size and pictures a second, and the rate that goes with them.
    pub(crate) shape: Shape,
    /// The most to send, in bit/s: less than that rate under a limit.
    pub(crate) most: u32,
}

/// What LiveKit asked since the last time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Asks {
    /// Somebody cannot go on without a keyframe.
    pub(crate) keyframe: bool,
    /// What fits, in bit/s, once that is known.
    pub(crate) bitrate: Option<u64>,
}

/// What to tell the encoder now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Orders {
    pub(crate) shape: Option<Shape>,
    pub(crate) keyframe: bool,
}

/// What a share is held back by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    /// The connection.
    Upload,
    /// The most that may be sent.
    Limit,
    /// The graphics card.
    Card,
}

/// One way to send less: the box of the size, and pictures a second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rung {
    max: Size,
    fps: u32,
}

/// The bits made since a moment, beside those asked for. Without keyframes:
/// one alone can be more than a second's worth.
#[derive(Debug, Clone, Copy)]
struct Bits {
    since: Instant,
    made: u64,
    /// In thousandths.
    asked: u64,
}

/// The pictures made since a moment, and those the encoder had no room for.
#[derive(Debug, Clone, Copy)]
struct Pictures {
    since: Instant,
    made: u64,
    skipped: u64,
}

impl Bits {
    fn since(now: Instant) -> Self {
        Self {
            since: now,
            made: 0,
            asked: 0,
        }
    }
}

impl Pictures {
    fn since(now: Instant) -> Self {
        Self {
            since: now,
            made: 0,
            skipped: 0,
        }
    }
}

/// See the module's own text.
#[derive(Debug)]
pub(crate) struct Control {
    wanted: Wanted,
    /// What LiveKit says fits.
    fits: Option<u64>,
    /// The size that goes out while nothing is held back.
    whole: Option<Size>,
    keys: Keys,
    /// The rate asked of the encoder, and when it last rose.
    rate: u32,
    rose: Instant,
    /// How far down it is, 0 is all the user wants, and what for.
    step: usize,
    held: Held,
    /// No step before this.
    settled: Instant,
    /// Since when there is too little bandwidth, and since when there is room
    /// for a step up.
    poor: Option<Instant>,
    room: Option<Instant>,
    /// How long there has to be room, and when the last step up was.
    room_for: Duration,
    up: Option<Instant>,
    /// The last step was one up.
    climbs: bool,
    bits: Bits,
    pictures: Pictures,
    /// The last time [`Self::next`] was asked.
    asked: Instant,
    /// The encoder's own count of what it left out.
    skipped: u64,
    rests: bool,
    told: Option<Shape>,
}

impl Control {
    pub(crate) fn new(wanted: Wanted, now: Instant) -> Self {
        Self {
            wanted,
            fits: None,
            whole: None,
            keys: Keys::default(),
            rate: 0,
            rose: now,
            step: 0,
            held: Held::Upload,
            settled: now + SETTLES,
            poor: None,
            room: None,
            room_for: ROOM_FOR,
            up: None,
            climbs: false,
            bits: Bits::since(now),
            pictures: Pictures::since(now),
            asked: now,
            skipped: 0,
            rests: false,
            told: None,
        }
    }

    /// The user or the server changed what is allowed.
    pub(crate) fn want(&mut self, wanted: Wanted, now: Instant) {
        if self.wanted == wanted {
            return;
        }
        // A limit alone does not bring back what the connection cannot take.
        if (self.wanted.mode, self.wanted.shape) != (wanted.mode, wanted.shape) {
            (self.step, self.up, self.room_for) = (0, None, ROOM_FOR);
            self.whole = None;
            self.unsettle(now);
        }
        self.wanted = wanted;
    }

    /// Nobody watches (any more): only a few pictures go out, which say
    /// nothing about the connection or the card.
    pub(crate) fn rest(&mut self, rests: bool, now: Instant) {
        if self.rests != rests {
            self.rests = rests;
            self.unsettle(now);
        }
    }

    /// A picture went out. `skipped` counts those the encoder left out so far.
    pub(crate) fn sent(&mut self, bytes: usize, key: bool, size: Size, skipped: u64) {
        if key {
            self.keys.made();
        } else {
            self.bits.made += u64::try_from(bytes).unwrap_or(0).saturating_mul(8);
        }
        if self.step == 0 {
            self.whole = Some(size);
        }
        self.pictures.made += 1;
        // The count starts again with the capture.
        self.pictures.skipped += skipped.saturating_sub(self.skipped);
        self.skipped = skipped;
    }

    /// What to tell the encoder now.
    pub(crate) fn next(&mut self, asks: Asks, now: Instant) -> Orders {
        self.keys.open |= asks.keyframe;
        self.fits = asks.bitrate.or(self.fits);
        let passed = now.duration_since(std::mem::replace(&mut self.asked, now));
        let passed = u64::try_from(passed.as_millis()).unwrap_or(0);
        self.bits.asked += u64::from(self.rate) * passed;
        if !self.rests && now >= self.settled {
            self.climb(now);
        }
        let shape = self.shape(now);
        let changed = self.told != Some(shape);
        if changed {
            self.told = Some(shape);
        }
        Orders {
            shape: changed.then_some(shape),
            keyframe: self.keys.order(now),
        }
    }

    /// What it is held back by, when it is.
    pub(crate) fn held(&self) -> Option<Held> {
        (self.step > 0).then_some(self.held)
    }

    /// The call takes the pictures anew, on a connection that says nothing yet.
    pub(crate) fn begin_again(&mut self, now: Instant) {
        self.fits = None;
        self.keys = Keys::default();
        self.unsettle(now);
    }

    fn unsettle(&mut self, now: Instant) {
        self.settled = now + SETTLES;
        self.count_anew(now);
    }

    fn count_anew(&mut self, now: Instant) {
        (self.poor, self.room) = (None, None);
        (self.bits, self.pictures) = (Bits::since(now), Pictures::since(now));
    }

    /// The ways to send less, from all the user wants down. Text stays
    /// readable the longest with fewer pictures, movement with smaller ones.
    fn rungs(&self) -> Vec<Rung> {
        const SIZES: [Size; 3] = [
            Size {
                width: 1920,
                height: 1080,
            },
            Size {
                width: 1280,
                height: 720,
            },
            Size {
                width: 960,
                height: 540,
            },
        ];
        let Shape { max, fps, .. } = self.wanted.shape;
        let full = pixels(self.whole.unwrap_or(max));
        let sizes = SIZES.into_iter().filter(|size| pixels(*size) < full);
        let rates = [30, 15, 5].into_iter().filter(|rate| *rate < fps);
        let mut rungs = vec![Rung { max, fps }];
        let mut add = |size: Option<Size>, rate: Option<u32>| {
            let last = rungs.last().copied().unwrap_or(Rung { max, fps });
            rungs.push(Rung {
                max: size.unwrap_or(last.max),
                fps: rate.unwrap_or(last.fps),
            });
        };
        match self.wanted.mode {
            ShareMode::Detail => {
                rates.for_each(|rate| add(None, Some(rate)));
                sizes.take(2).for_each(|size| add(Some(size), None));
            }
            ShareMode::Motion => {
                sizes.for_each(|size| add(Some(size), None));
                rates.take(2).for_each(|rate| add(None, Some(rate)));
            }
        }
        rungs
    }

    /// The pixels of a rung's picture.
    fn sends(&self, rung: Rung) -> u64 {
        pixels(rung.max).min(self.whole.map_or(LARGEST, pixels))
    }

    /// The rate a rung gets when nothing limits it, in bit/s. Pictures that
    /// come further apart have more that is new.
    fn worth(&self, rung: Rung) -> u64 {
        let Shape { max, fps, bitrate } = self.wanted.shape;
        let fps = u64::from(fps.max(1));
        let whole = u64::from(bitrate) * (fps + u64::from(rung.fps)) / (fps * 2);
        let full = pixels(max).clamp(1, FULL_RATE_FROM);
        (whole * self.sends(rung).min(full) / full).max(whole / 4)
    }

    /// The least that looks like something, in bit/s: a fiftieth of a bit for
    /// each pixel.
    fn needs(&self, rung: Rung) -> u64 {
        let least = self.sends(rung) * u64::from(rung.fps) / 50;
        least.min(self.worth(rung) / 3)
    }

    /// What may go out, in bit/s.
    fn allowed(&self) -> u64 {
        let most = u64::from(self.wanted.most);
        self.fits.map_or(most, |fits| fits.min(most))
    }

    /// Takes a step down or up when it is time.
    fn climb(&mut self, now: Instant) {
        let rungs = self.rungs();
        let last = rungs.len().saturating_sub(1);
        self.step = self.step.min(last);
        let Some(rung) = rungs.get(self.step).copied() else {
            return;
        };
        let allowed = self.allowed();
        let poor = allowed < self.needs(rung);
        let too_much = self.sends_too_much(now);
        let slow = self.card_is_slow(now);
        self.poor = (poor).then(|| self.poor.unwrap_or(now));
        let poor_long = self
            .poor
            .is_some_and(|since| now.duration_since(since) >= POOR_FOR);
        if poor_long || too_much || slow {
            if self.step < last {
                tracing::debug!(target: "owncord_voice", poor, too_much, slow, step = self.step + 1, "the shared screen steps down");
                // Further steps down of the same trouble change nothing.
                if let Some(up) = self.up.take() {
                    self.room_for = if now.duration_since(up) >= self.room_for {
                        ROOM_FOR
                    } else {
                        (self.room_for * 2).min(ROOM_MOST)
                    };
                }
                let connection = self.fits.is_none_or(|f| f < u64::from(self.wanted.most));
                self.held = match (slow, connection) {
                    (true, _) => Held::Card,
                    (_, true) => Held::Upload,
                    _ => Held::Limit,
                };
                self.step += 1;
                self.climbs = false;
                self.count_anew(now);
            }
            return;
        }
        let above = self.step.checked_sub(1).and_then(|step| rungs.get(step));
        let fits = above.is_some_and(|rung| {
            let needs = self.needs(*rung);
            let easily = (needs * 3 / 2).min(u64::from(self.wanted.most));
            allowed >= needs && allowed >= easily
        });
        self.room = fits.then(|| self.room.unwrap_or(now));
        let room_for = if self.climbs {
            ROOM_NEXT
        } else {
            self.room_for
        };
        if self
            .room
            .is_some_and(|since| now.duration_since(since) >= room_for)
        {
            tracing::debug!(target: "owncord_voice", step = self.step - 1, "the shared screen steps up");
            self.up = Some(now);
            self.step -= 1;
            self.climbs = true;
            self.count_anew(now);
        }
    }

    /// Whether the encoder gave clearly more than it was asked for. libwebrtc
    /// drops nothing of ready-made video: too much is only late.
    fn sends_too_much(&mut self, now: Instant) -> bool {
        let Bits { since, made, asked } = self.bits;
        if now.duration_since(since) < POOR_FOR {
            return false;
        }
        self.bits = Bits::since(now);
        made.saturating_mul(1000) / 115 * 100 > asked
    }

    /// Whether more than a third of the pictures found the encoder full.
    fn card_is_slow(&mut self, now: Instant) -> bool {
        let Pictures {
            since,
            made,
            skipped,
        } = self.pictures;
        if now.duration_since(since) < SLOW_FOR {
            return false;
        }
        self.pictures = Pictures::since(now);
        skipped * 2 > made
    }

    fn shape(&mut self, now: Instant) -> Shape {
        let rungs = self.rungs();
        let Rung { max, fps } = rungs
            .get(self.step)
            .or(rungs.last())
            .copied()
            .unwrap_or(Rung {
                max: self.wanted.shape.max,
                fps: self.wanted.shape.fps,
            });
        let worth = self.worth(Rung { max, fps });
        let goal = u32::try_from(self.allowed().min(worth))
            .unwrap_or(u32::MAX)
            .max(LEAST);
        // Down at once; up in steps that are worth a change.
        let up = goal > self.rate
            && now.duration_since(self.rose) >= RISE_GAP
            && u64::from(goal) * 10 >= u64::from(self.rate) * 11;
        if goal < self.rate || up || self.rate == 0 {
            if goal > self.rate {
                self.rose = now;
            }
            self.rate = goal;
        }
        Shape {
            max,
            fps,
            bitrate: self.rate,
        }
    }
}

fn pixels(size: Size) -> u64 {
    (u64::from(size.width) * u64::from(size.height)).min(LARGEST)
}

#[cfg(test)]
mod tests;
