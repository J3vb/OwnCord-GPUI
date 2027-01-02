//! Videos in messages (D-700): the pictures and the sound of an MP4, MOV,
//! WebM or Matroska file, read while the file arrives ([`VideoFile`]). A
//! [`Poster`] is the first picture and what the file says about itself; a
//! [`Showing`] plays it.
//!
//! H.264, H.265, VP8, VP9 and AV1 are decoded in Rust, on threads of their own.
//! Anything else is [`VideoError::Unsupported`]: the app offers the system's
//! player for it.

mod decoder;
mod file;
mod load;
mod mp4;
mod picture;
mod play;
mod sound;
mod tone;
mod webm;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Duration;

pub use file::VideoFile;
pub use load::{Load, PartFetch, load_poster, load_showing, start_load};
pub use owncord_transport::MediaPart;
pub use picture::Picture;
pub use play::{Showing, SilentClock};

use self::decoder::Decoder;
use self::mp4::Mp4;
use self::webm::Webm;

/// The most pixels a picture may have: 4K, as a camera or a screen has it.
pub const MAX_PIXELS: u64 = 4096 * 2304;

/// The longest a video may play: a week.
const MAX_LENGTH: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// How many packets may go by without a picture that can be shown.
const MAX_BLIND: usize = 240;

/// How many pictures before the start of the video are decoded for the first
/// one: ten seconds of 60 a second.
const MAX_LEAD: usize = 600;

/// How many pictures may be decoded before one that is shown first: as many
/// as H.264 and H.265 let one wait.
const REORDER: usize = 16;

/// Why a video does not play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoError {
    /// The file did not arrive (network, gone, too large).
    Fetch,
    /// Not a file or a format this client reads.
    Unsupported,
    /// The file is damaged.
    Corrupt,
    /// Nobody watches it anymore.
    Stopped,
}

/// The format of the pictures, with the setup its decoder needs.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Codec {
    H264(Arc<[u8]>),
    H265(Arc<[u8]>),
    Vp8,
    Vp9,
    Av1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SoundCodec {
    Aac,
    Mp3,
    Opus,
}

/// The format of the sound of an MP4.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SoundFormat {
    codec: SoundCodec,
    setup: Vec<u8>,
    rate: u32,
    channels: u16,
}

/// How numbers stand for colors: the matrix and the transfer by their numbers
/// in ITU-T H.273, and whether black is 0 (`full`) or 16.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Colors {
    matrix: u8,
    transfer: u8,
    full: bool,
}

impl Colors {
    /// What pictures say about themselves; `None` when that is nothing. 0 is
    /// not a number an encoder may give and counts as unknown (2).
    fn said(matrix: u8, transfer: u8, full: bool) -> Option<Self> {
        let known = |number: u8| if number == 0 { 2 } else { number };
        let (matrix, transfer) = (known(matrix), known(transfer));
        (matrix != 2 || full).then_some(Self {
            matrix,
            transfer,
            full,
        })
    }

    /// These, with what they leave unknown taken from `file`.
    fn or_from(self, file: Self) -> Self {
        let known = |own: u8, other: u8| if own == 2 { other } else { own };
        Self {
            matrix: known(self.matrix, file.matrix),
            transfer: known(self.transfer, file.transfer),
            full: self.full,
        }
    }
}

/// How the camera was held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    None,
    /// Shown a quarter turn clockwise.
    Right,
    Half,
    Left,
}

/// What the file says about its pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shape {
    width: u32,
    height: u32,
    turn: Turn,
    colors: Option<Colors>,
}

impl Shape {
    fn new(width: u32, height: u32, colors: Option<Colors>) -> Self {
        Self {
            width,
            height,
            turn: Turn::None,
            colors,
        }
    }

    /// The size it is shown at.
    fn shown(&self) -> (u32, u32) {
        match self.turn {
            Turn::None | Turn::Half => (self.width, self.height),
            Turn::Left | Turn::Right => (self.height, self.width),
        }
    }
}

/// A picture or a packet of sound as the file has it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Unit {
    /// When it is shown or heard, in nanoseconds. What is before 0 is not.
    time: i64,
    /// Nothing after it in the file is shown earlier than this.
    settled: i64,
    /// When one after it in the file takes its place, as far as is known.
    next: i64,
    /// Decoding can start here.
    key: bool,
    data: Vec<u8>,
    /// Frames of sound to leave out at its start and its end.
    trim: (u64, u64),
}

impl Unit {
    /// Says what is known from `times`, those of the ones that follow.
    fn before(&mut self, times: impl Iterator<Item = i64>) {
        self.next = times.filter(|t| *t > self.time).min().unwrap_or(i64::MAX);
    }
}

/// `ticks` of `scale` a second, in nanoseconds.
fn nanos(ticks: i64, scale: u32) -> i64 {
    let all = i128::from(ticks) * 1_000_000_000 / i128::from(scale.max(1));
    i64::try_from(all).unwrap_or(if ticks < 0 { i64::MIN } else { i64::MAX })
}

fn duration(nanos: i64) -> Duration {
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(0))
}

/// The two kinds of file.
#[derive(Debug, Clone)]
enum Source {
    Mp4(Arc<Mp4>),
    Webm(Arc<Webm>),
}

/// The packets of one track, from a place on.
enum Units {
    Mp4(mp4::Samples),
    Webm(Box<webm::Packets>),
}

impl Units {
    fn next(&mut self) -> Result<Option<Unit>, VideoError> {
        match self {
            Self::Mp4(samples) => samples.next(),
            Self::Webm(packets) => packets.next(),
        }
    }
}

/// A video whose file can be read.
#[derive(Debug)]
pub struct Video {
    source: Source,
    codec: Codec,
    shape: Shape,
}

/// What shows of a video before it plays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Poster {
    /// The first picture.
    pub picture: Picture,
    /// The size its pictures are shown at.
    pub size: (u32, u32),
    /// How long it plays, when the file says so.
    pub length: Option<Duration>,
}

/// Runs `work`; a file that makes a library panic is a damaged one (G-446).
fn guarded<T>(work: impl FnOnce() -> Result<T, VideoError>) -> Result<T, VideoError> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or(Err(VideoError::Corrupt))
}

impl Video {
    /// Reads what `file` holds. Blocks while that arrives.
    pub fn open(file: Arc<VideoFile>) -> Result<Self, VideoError> {
        guarded(|| Self::read(file, true))
    }

    /// The first picture of `file`, about as large as `fit` pixels, and what
    /// goes with it. Blocks while its parts arrive.
    pub fn poster(file: Arc<VideoFile>, fit: (u32, u32)) -> Result<Poster, VideoError> {
        guarded(|| {
            let video = Self::read(file, false)?;
            let picture = video.first(fit)?;
            let size = match video.shape.shown() {
                (0, _) | (_, 0) => (picture.width, picture.height),
                size => size,
            };
            let length = match &video.source {
                Source::Mp4(mp4) => mp4.stated_length(),
                Source::Webm(webm) => webm.stated_length(),
            };
            Ok(Poster {
                picture,
                size,
                length: length.map(duration),
            })
        })
    }

    /// With `sounds` up to where the file's sound is known.
    fn read(file: Arc<VideoFile>, sounds: bool) -> Result<Self, VideoError> {
        let head = file.read(0, file.len().min(16))?;
        let source = if mp4::is_mp4(&head) {
            Source::Mp4(Arc::new(Mp4::open(file, sounds)?))
        } else if crate::clips::webm::is_webm(&head) {
            Source::Webm(Arc::new(Webm::open(file)?))
        } else {
            return Err(VideoError::Unsupported);
        };
        let (codec, shape) = match &source {
            Source::Mp4(mp4) => (mp4.codec(), mp4.shape()),
            Source::Webm(webm) => (webm.codec(), webm.shape()),
        };
        Ok(Self {
            source,
            codec,
            shape,
        })
    }

    /// The pictures from the last place at or before `time` where decoding
    /// can start.
    fn pictures(&self, time: i64) -> Result<Units, VideoError> {
        Ok(match &self.source {
            Source::Mp4(mp4) => Units::Mp4(mp4.pictures(time)?),
            Source::Webm(webm) => Units::Webm(Box::new(webm.pictures(time)?)),
        })
    }

    /// The last time at or before `time` where decoding can start, when that
    /// is known. With `look` it is looked for in the file, which may block.
    fn start_near(&self, time: i64, look: bool) -> Option<i64> {
        match &self.source {
            Source::Mp4(mp4) => mp4.start_near(time, look),
            Source::Webm(webm) => webm.start_near(time, look),
        }
    }

    fn sound(&self, time: i64) -> Result<Units, VideoError> {
        Ok(match &self.source {
            Source::Mp4(mp4) => Units::Mp4(mp4.sound_from(time)?),
            Source::Webm(webm) => Units::Webm(Box::new(webm.sound_from(time)?)),
        })
    }

    /// How long it plays. Blocks for the end of the file when its start does not
    /// say so.
    fn length(&self) -> Result<Duration, VideoError> {
        let length = match &self.source {
            Source::Mp4(mp4) => mp4.length()?,
            Source::Webm(webm) => webm.length()?,
        };
        let length = duration(length);
        if length > MAX_LENGTH {
            return Err(VideoError::Unsupported);
        }
        Ok(length)
    }

    fn first(&self, fit: (u32, u32)) -> Result<Picture, VideoError> {
        let mut units = self.pictures(0)?;
        let mut decoder = Decoder::new(&self.codec)?;
        let mut held = play::Held::default();
        for n in 0..MAX_LEAD + MAX_BLIND {
            let Some(unit) = units.next()? else {
                return held.take_first().ok_or(VideoError::Corrupt);
            };
            let early = unit.next <= 0 && n < MAX_LEAD;
            let mut painted = None;
            // A packet that cannot be decoded is left out, as players do.
            let done = decoder.decode(&unit.data, &mut |planes| {
                if !early {
                    painted = picture::paint(&planes, &self.shape, fit).ok();
                }
            });
            if done == Err(VideoError::Unsupported) {
                return Err(VideoError::Unsupported);
            }
            if let Some(picture) = painted {
                held.add(unit.time, picture);
            }
            if let Some(picture) = held.first_until(unit.settled) {
                return Ok(picture);
            }
        }
        held.take_first().ok_or(VideoError::Corrupt)
    }
}
