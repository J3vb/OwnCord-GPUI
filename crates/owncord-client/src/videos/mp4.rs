//! Where the pictures and the sound of an MP4 or MOV file are (ISO/IEC
//! 14496-12, 14496-14 and the QuickTime file format). Only the boxes that say
//! so are read, from a file that may still be arriving, and every number in
//! them is held against the size of the box and of the file (D-701).

mod boxes;
mod entry;
mod fragments;
mod index;
mod tables;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use self::boxes::{Boxes, Fields, full};
use self::index::{Index, Part, Sample};
use super::file::{RUN, VideoFile};
use super::{Codec, REORDER, Shape, SoundFormat, Turn, Unit, VideoError};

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

/// How many fragments may go by before one has sound, and how many of the last
/// ones are asked how long the file plays.
const MAX_LOOK: usize = 8;

/// A box of more bytes is stepped over from its front: looking back over it
/// from the end of the file takes too long to fetch.
const LARGE: u64 = 4 * RUN;

/// An MP4 or MOV file whose tracks are known. One written in fragments says
/// along the way where its samples are: those boxes are read as they are
/// needed.
#[derive(Debug)]
pub(super) struct Mp4 {
    file: Arc<VideoFile>,
    codec: Codec,
    shape: Shape,
    sound: Option<SoundFormat>,
    index: Mutex<Index>,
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
    /// Reads the boxes of `file` up to the first pictures, and up to the first
    /// sound when that is played too (`sounds`).
    pub(super) fn open(file: Arc<VideoFile>, sounds: bool) -> Result<Self, VideoError> {
        let mut at = 0;
        for _ in 0..MAX_BOXES {
            let Some(outer) = boxes::outer(&file, at)? else {
                break;
            };
            if outer.name == *b"moov" {
                let moov = outer.read(&file, MAX_INDEX)?;
                let mut mp4 = Movie::read(&moov, &file)?.done(file, outer.end)?;
                mp4.begin(sounds)?;
                return Ok(mp4);
            }
            at = outer.end;
        }
        Err(VideoError::Unsupported)
    }

    fn begin(&mut self, sounds: bool) -> Result<(), VideoError> {
        let index = self.until(|index| !index.pictures.samples.is_empty())?;
        if index.pictures.samples.is_empty() {
            return Err(VideoError::Corrupt);
        }
        drop(index);
        let is_quiet = |index: &Index| {
            let sound = index.sound.as_ref();
            sound.is_some_and(|part| part.samples.is_empty())
        };
        if sounds {
            let until = self.index().fragments + MAX_LOOK;
            drop(self.until(|index| !is_quiet(index) || index.fragments >= until)?);
        }
        // A track that stays empty is none: it would be looked for up to the
        // end of the file.
        if is_quiet(&self.index()) {
            self.index().sound = None;
            self.sound = None;
        }
        Ok(())
    }

    fn index(&self) -> MutexGuard<'_, Index> {
        self.index.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads on until `enough` is known, or nothing more is to be read.
    fn until(&self, enough: impl Fn(&Index) -> bool) -> Result<MutexGuard<'_, Index>, VideoError> {
        loop {
            let index = self.index();
            if index.more.is_none() || enough(&index) {
                return Ok(index);
            }
            drop(index);
            self.more()?;
        }
    }

    /// Reads the next box; `false` when there is none. The pictures and the
    /// sound are read at the same time: one that waits for the file here does
    /// not hold up the other.
    fn more(&self) -> Result<bool, VideoError> {
        let (at, left) = {
            let index = self.index();
            let Some(at) = index.more else {
                return Ok(false);
            };
            (at, index.left)
        };
        let read = || {
            let Some(outer) = boxes::outer(&self.file, at)? else {
                return Ok(None);
            };
            let moof = if outer.name == *b"moof" {
                outer.read(&self.file, left)?
            } else {
                Vec::new()
            };
            Ok(Some((outer.end, moof)))
        };
        let next = match read() {
            // What is damaged further on ends there.
            Err(VideoError::Corrupt | VideoError::Unsupported) => None,
            next => next?,
        };
        let (next, moof) = next.unzip();
        let moof = moof.unwrap_or_default();
        let mut index = self.index();
        if index.more == Some(at) {
            index.boxes += 1;
            index.fragments += usize::from(!moof.is_empty());
            index.more = next.filter(|_| index.boxes < MAX_BOXES);
            index.left -= moof.len() as u64;
            fragments::add(&moof, at, &self.file, &mut index);
        }
        Ok(true)
    }

    pub(super) fn codec(&self) -> Codec {
        self.codec.clone()
    }

    pub(super) fn shape(&self) -> Shape {
        self.shape
    }

    pub(super) fn sound(&self) -> Option<&SoundFormat> {
        self.sound.as_ref()
    }

    /// How long it plays, unless the rest of its fragments says more.
    pub(super) fn stated_length(&self) -> Option<i64> {
        let index = self.index();
        index.more.is_none().then(|| index.length())
    }

    /// Reads on over the large boxes that come next, and the fragments
    /// between them.
    fn step_over_large(&self) -> Result<(), VideoError> {
        for _ in 0..2 * MAX_LOOK {
            let Some(at) = self.index().more else {
                break;
            };
            let next = boxes::outer(&self.file, at)?;
            if next.is_some_and(|b| b.name != *b"moof" && b.end - at <= LARGE) {
                break;
            }
            self.more()?;
        }
        Ok(())
    }

    /// When the last picture or sound ends, in nanoseconds. The last fragments
    /// say so; where one only says that it follows the others, all are read.
    pub(super) fn length(&self) -> Result<i64, VideoError> {
        self.step_over_large()?;
        let (from, empty) = {
            let index = self.index();
            let Some(from) = index.more else {
                return Ok(index.length());
            };
            (from, index.without_samples())
        };
        let (mut pictures, mut sound) = (false, empty.sound.is_none());
        let (mut length, mut looks, mut is_undated) = (0, 0, false);
        self.file.find_last(*b"moof", from, |at| {
            // The size is in front of the name.
            let at = at.saturating_sub(4);
            if !fragments::is_moof(&self.file, at)? {
                return Ok(None);
            }
            looks += 1;
            let moof = match boxes::outer(&self.file, at) {
                Ok(Some(outer)) => outer.read(&self.file, MAX_INDEX),
                Ok(None) => Ok(Vec::new()),
                Err(why) => Err(why),
            };
            match moof {
                Ok(moof) if !fragments::says_when(&moof) => is_undated = true,
                // On its own: how long its last picture lasts is not what one
                // before it says.
                Ok(moof) => {
                    let mut one = empty.without_samples();
                    fragments::add(&moof, at, &self.file, &mut one);
                    length = length.max(one.length());
                    pictures |= !one.pictures.samples.is_empty();
                    sound |= one.sound.is_some_and(|part| !part.samples.is_empty());
                }
                Err(why @ (VideoError::Fetch | VideoError::Stopped)) => return Err(why),
                // One that broke off; those before it may be whole.
                _ => {}
            }
            Ok((is_undated || looks == MAX_LOOK || (pictures && sound)).then_some(()))
        })?;
        if is_undated || !pictures {
            return Ok(self.until(|_| false)?.length());
        }
        Ok(length.max(self.index().length()))
    }

    /// The last time at or before `time` where decoding can start. With
    /// `look` the boxes up to there are read, which may block.
    pub(super) fn start_near(&self, time: i64, look: bool) -> Option<i64> {
        let index = if look {
            self.until(|index| index.pictures.reaches(time)).ok()?
        } else {
            self.index()
        };
        let part = &index.pictures;
        let start = part.samples.get(part.start(time))?;
        Some(part.nanos(start))
    }

    fn samples(self: &Arc<Self>, sound: bool, time: i64) -> Result<Samples, VideoError> {
        let index = self.until(|index| index.part(sound).is_none_or(|part| part.reaches(time)))?;
        let next = index.part(sound).map_or(0, |part| part.start(time));
        Ok(Samples {
            mp4: Arc::clone(self),
            sound,
            next,
        })
    }

    /// The pictures from the last place at or before `time` where decoding
    /// can start.
    pub(super) fn pictures(self: &Arc<Self>, time: i64) -> Result<Samples, VideoError> {
        self.samples(false, time)
    }

    /// The sound from `time` on.
    pub(super) fn sound_from(self: &Arc<Self>, time: i64) -> Result<Samples, VideoError> {
        self.samples(true, time)
    }
}

impl Samples {
    pub(super) fn next(&mut self) -> Result<Option<Unit>, VideoError> {
        let ix = self.next;
        // Those after it say when it goes.
        let enough = |part: &Part| part.samples.len() > ix + REORDER;
        let index = (self.mp4).until(|index| index.part(self.sound).is_none_or(enough))?;
        let found = index.part(self.sound).and_then(|part| part.unit(ix));
        drop(index);
        self.next += 1;
        let Some((sample, mut unit)) = found else {
            return Ok(None);
        };
        if sample.len > MAX_SAMPLE {
            return Err(VideoError::Corrupt);
        }
        unit.data = self.mp4.file.read(sample.at, sample.len.into())?;
        Ok(Some(unit))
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

    /// The file, whose boxes behind this one start at `after`.
    fn done(self, file: Arc<VideoFile>, after: u64) -> Result<Mp4, VideoError> {
        let (codec, shape, pictures) = self.pictures.ok_or(VideoError::Unsupported)?;
        let (sound, part) = self.sound.unzip();
        Ok(Mp4 {
            file,
            codec,
            shape,
            sound,
            index: Mutex::new(Index {
                pictures,
                sound: part,
                defaults: self.defaults,
                more: self.fragmented.then_some(after),
                boxes: 0,
                fragments: 0,
                left: MAX_INDEX,
            }),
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
