//! Where the pictures and the sound of an MP4 or MOV file are (ISO/IEC
//! 14496-12, 14496-14 and the QuickTime file format). Only the boxes that say
//! so are read, from a file that may still be arriving, and every number in
//! them is held against the size of the box and of the file (D-701).

mod boxes;
mod entry;
mod fragments;
mod tables;

use std::sync::Arc;

use self::boxes::{Boxes, Fields, full};
use super::file::VideoFile;
use super::{Codec, REORDER, Shape, SoundFormat, Turn, Unit, VideoError, nanos};

/// The most bytes the boxes about the tracks may take together: some twenty
/// hours of video.
const MAX_INDEX: u64 = 64 * 1024 * 1024;

/// The most pieces (pictures, packets of sound) of one track.
const MAX_SAMPLES: usize = 2_000_000;

/// The most bytes of one of them: far more than a picture of the largest size
/// takes.
const MAX_SAMPLE: u32 = 32 * 1024 * 1024;

/// The most boxes a file may be made of.
const MAX_BOXES: usize = 200_000;

/// One picture or packet of sound in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sample {
    at: u64,
    len: u32,
    /// Decoding can start here.
    key: bool,
    /// When it is shown, in the track's own ticks.
    time: i64,
}

/// A track that can be read.
#[derive(Debug, Clone)]
struct Track<F> {
    format: F,
    samples: Vec<Sample>,
    /// The first time of all samples from each one on.
    settled: Vec<i64>,
    /// Ticks a second.
    scale: u32,
    /// How long it lasts, in ticks.
    length: i64,
}

impl<F> Track<F> {
    fn new(format: F, part: Part) -> Self {
        let mut settled: Vec<i64> = part.samples.iter().map(|s| s.time).collect();
        let mut least = i64::MAX;
        for time in settled.iter_mut().rev() {
            least = least.min(*time);
            *time = least;
        }
        let last = part.samples.iter().map(|s| s.time).max().unwrap_or(0);
        Self {
            format,
            settled,
            scale: part.scale,
            length: last.saturating_add(i64::from(part.last)),
            samples: part.samples,
        }
    }

    /// The last sample at or before `time` (in nanoseconds) where decoding
    /// can start; the first one there is when all are later.
    fn start(&self, time: i64) -> usize {
        let mut best = None;
        for (ix, sample) in self.samples.iter().enumerate().filter(|(_, s)| s.key) {
            if best.is_some() && nanos(sample.time, self.scale) > time {
                break;
            }
            best = Some(ix);
        }
        best.unwrap_or(0)
    }

    fn unit(&self, file: &VideoFile, ix: usize) -> Result<Option<Unit>, VideoError> {
        let (Some(sample), Some(settled)) = (self.samples.get(ix), self.settled.get(ix + 1..))
        else {
            return Ok(None);
        };
        if sample.len > MAX_SAMPLE {
            return Err(VideoError::Corrupt);
        }
        let settled = settled.first().map_or(i64::MAX, |t| nanos(*t, self.scale));
        let mut unit = Unit {
            time: nanos(sample.time, self.scale),
            settled,
            next: i64::MAX,
            key: sample.key,
            data: file.read(sample.at, sample.len.into())?,
            trim: (0, 0),
        };
        let later = self.samples.iter().skip(ix + 1).take(REORDER);
        unit.before(later.map(|s| nanos(s.time, self.scale)));
        Ok(Some(unit))
    }
}

/// What the boxes say about one track, before it is known what it holds.
#[derive(Debug, Default)]
struct Part {
    id: u32,
    scale: u32,
    samples: Vec<Sample>,
    /// How long the last sample lasts.
    last: u32,
    /// What the edit list takes off every time.
    shift: i64,
    /// Where the next fragment goes on.
    next: i64,
}

/// An MP4 or MOV file whose boxes are read.
#[derive(Debug)]
pub(super) struct Mp4 {
    file: Arc<VideoFile>,
    pictures: Track<(Codec, Shape)>,
    sound: Option<Track<SoundFormat>>,
    /// Not all fragments were read.
    partly: bool,
}

/// The pictures or the sound of a file, from a place on.
pub(super) struct Samples {
    mp4: Arc<Mp4>,
    sound: bool,
    next: usize,
}

/// Whether a file that starts with `head` is an MP4 or MOV.
pub(super) fn is_mp4(head: &[u8]) -> bool {
    let first: [&[u8]; 7] = [
        b"ftyp", b"moov", b"mdat", b"wide", b"free", b"skip", b"pnot",
    ];
    head.get(4..8).is_some_and(|name| first.contains(&name))
}

impl Mp4 {
    /// Reads the boxes of `file`. Of one written in fragments all are read
    /// when `whole`, else up to the first pictures.
    pub(super) fn open(file: Arc<VideoFile>, whole: bool) -> Result<Self, VideoError> {
        let mut at = 0;
        let mut index = Vec::new();
        let mut found = None;
        for _ in 0..MAX_BOXES {
            let Some(outer) = boxes::outer(&file, at)? else {
                break;
            };
            if outer.name == *b"moov" && found.is_none() {
                index = outer.read(&file, MAX_INDEX)?;
                let movie = Movie::read(&index, &file)?;
                if !movie.fragmented {
                    return movie.done(file, false);
                }
                found = Some(movie);
            } else if outer.name == *b"moof"
                && let Some(movie) = &mut found
            {
                let left = MAX_INDEX.saturating_sub(index.len() as u64);
                let moof = outer.read(&file, left)?;
                fragments::add(&moof, at, &file, movie);
                index.extend_from_slice(&moof);
                if !whole && movie.has_pictures() {
                    break;
                }
            }
            at = outer.end;
        }
        found.ok_or(VideoError::Unsupported)?.done(file, !whole)
    }

    pub(super) fn codec(&self) -> Codec {
        self.pictures.format.0.clone()
    }

    pub(super) fn shape(&self) -> Shape {
        self.pictures.format.1
    }

    /// How long it plays, unless the rest of its fragments says more.
    pub(super) fn stated_length(&self) -> Option<i64> {
        (!self.partly).then(|| self.length())
    }

    pub(super) fn start_near(&self, time: i64) -> Option<i64> {
        let track = &self.pictures;
        let start = track.samples.get(track.start(time))?;
        Some(nanos(start.time, track.scale))
    }

    /// When the last picture or sound ends, in nanoseconds.
    pub(super) fn length(&self) -> i64 {
        let sound = self.sound.as_ref();
        let sound = sound.map_or(0, |s| nanos(s.length, s.scale));
        nanos(self.pictures.length, self.pictures.scale).max(sound)
    }

    pub(super) fn sound(&self) -> Option<&SoundFormat> {
        self.sound.as_ref().map(|s| &s.format)
    }

    /// The pictures from the last place at or before `time` where decoding
    /// can start.
    pub(super) fn pictures(self: &Arc<Self>, time: i64) -> Samples {
        Samples {
            mp4: Arc::clone(self),
            sound: false,
            next: self.pictures.start(time),
        }
    }

    /// The sound from `time` on.
    pub(super) fn sound_from(self: &Arc<Self>, time: i64) -> Samples {
        let sound = self.sound.as_ref();
        Samples {
            mp4: Arc::clone(self),
            sound: true,
            next: sound.map_or(0, |s| s.start(time)),
        }
    }
}

impl Samples {
    pub(super) fn next(&mut self) -> Result<Option<Unit>, VideoError> {
        let Mp4 {
            file,
            pictures,
            sound,
            ..
        } = &*self.mp4;
        let ix = self.next;
        self.next += 1;
        match (self.sound, sound) {
            (false, _) => pictures.unit(file, ix),
            (true, Some(sound)) => sound.unit(file, ix),
            (true, None) => Ok(None),
        }
    }
}

/// The `moov` box: the first track of pictures and the first of sound.
struct Movie {
    fragmented: bool,
    pictures: Option<(Codec, Shape, Part)>,
    sound: Option<(SoundFormat, Part)>,
    defaults: Vec<fragments::Defaults>,
}

impl Movie {
    fn read(moov: &[u8], file: &VideoFile) -> Result<Self, VideoError> {
        let mut movie = Self {
            fragmented: false,
            pictures: None,
            sound: None,
            defaults: Vec::new(),
        };
        let scale = full(boxes::find(moov, &[b"mvhd"]).unwrap_or_default());
        let scale = scale.map_or(0, |(version, _, mut at)| {
            at.skip(if version == 1 { 16 } else { 8 });
            at.u32().unwrap_or(0)
        });
        for (name, body) in Boxes(moov) {
            match &name {
                b"trak" => movie.track(body, scale, file)?,
                b"mvex" => {
                    movie.fragmented = true;
                    movie.defaults = fragments::defaults(body);
                }
                _ => {}
            }
        }
        Ok(movie)
    }

    fn track(&mut self, trak: &[u8], scale: u32, file: &VideoFile) -> Result<(), VideoError> {
        let Some(mdia) = boxes::find(trak, &[b"mdia"]) else {
            return Ok(());
        };
        let handler = full(boxes::find(mdia, &[b"hdlr"]).unwrap_or_default());
        let handler = handler.and_then(|(_, _, mut at)| {
            at.skip(4);
            at.name()
        });
        let entry = boxes::find(mdia, &[b"minf", b"stbl", b"stsd"]).unwrap_or_default();
        let entry = full(entry).and_then(|(_, _, mut at)| {
            at.skip(4);
            Boxes(at.rest()).next()
        });
        let Some((kind, entry)) = entry else {
            return Ok(());
        };
        match handler.as_ref() {
            Some(b"vide") if self.pictures.is_none() => {
                let (id, turn) = tables::head(trak);
                let (codec, mut shape) = entry::pictures(&kind, entry)?;
                shape.turn = turn;
                let part = tables::part(trak, id, scale, file)?;
                self.pictures = Some((codec, shape, part));
            }
            Some(b"soun") if self.sound.is_none() => {
                // A video whose sound this client cannot read plays without.
                if let Some(format) = entry::sound(&kind, entry) {
                    let (id, _) = tables::head(trak);
                    self.sound = Some((format, tables::part(trak, id, scale, file)?));
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn has_pictures(&self) -> bool {
        (self.pictures.as_ref()).is_some_and(|(_, _, part)| !part.samples.is_empty())
    }

    /// The track with this id.
    fn part(&mut self, id: u32) -> Option<&mut Part> {
        let pictures = self.pictures.as_mut().map(|(_, _, part)| part);
        let sound = self.sound.as_mut().map(|(_, part)| part);
        (pictures.into_iter().chain(sound)).find(|part| part.id == id)
    }

    fn done(self, file: Arc<VideoFile>, partly: bool) -> Result<Mp4, VideoError> {
        let (codec, shape, part) = self.pictures.ok_or(VideoError::Unsupported)?;
        if part.samples.is_empty() {
            return Err(VideoError::Corrupt);
        }
        let sound = self.sound.filter(|(_, part)| !part.samples.is_empty());
        Ok(Mp4 {
            file,
            pictures: Track::new((codec, shape), part),
            sound: sound.map(|(format, part)| Track::new(format, part)),
            partly,
        })
    }
}

/// The turn a track's matrix asks for.
fn turn(mut matrix: Fields<'_>) -> Turn {
    let mut n = || matrix.u32().unwrap_or(0).cast_signed().signum();
    let (a, b) = (n(), n());
    n();
    let (c, d) = (n(), n());
    match (a, b, c, d) {
        (0, 1, -1, 0) => Turn::Right,
        (-1, 0, 0, -1) => Turn::Half,
        (0, -1, 1, 0) => Turn::Left,
        _ => Turn::None,
    }
}
