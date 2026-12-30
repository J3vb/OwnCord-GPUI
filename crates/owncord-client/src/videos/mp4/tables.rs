//! The tables of a track (`stbl`): where each of its samples is, when it is
//! shown, and where decoding can start.

use super::boxes::{Fields, find, full};
use super::{MAX_SAMPLES, Part, Sample, Turn, turn};
use crate::videos::VideoError;
use crate::videos::file::VideoFile;

/// The id of a track, and the turn its pictures are shown with.
pub(super) fn head(trak: &[u8]) -> (u32, Turn) {
    let read = || {
        let (version, _, mut at) = full(find(trak, &[b"tkhd"])?)?;
        at.skip(if version == 1 { 16 } else { 8 });
        let id = at.u32()?;
        at.skip(if version == 1 { 28 } else { 24 });
        Some((id, turn(at)))
    };
    read().unwrap_or((0, Turn::None))
}

/// The samples of `trak`. `movie` is how many ticks a second the movie has.
pub(super) fn part(trak: &[u8], id: u32, movie: u32, file: &VideoFile) -> Result<Part, VideoError> {
    let mdhd = full(find(trak, &[b"mdia", b"mdhd"]).unwrap_or_default());
    let scale = mdhd.and_then(|(version, _, mut at)| {
        at.skip(if version == 1 { 16 } else { 8 });
        at.u32()
    });
    let scale = scale.filter(|s| *s > 0).ok_or(VideoError::Corrupt)?;
    let mut part = Part {
        id,
        scale,
        shift: shift(trak, scale, movie),
        ..Part::default()
    };
    let table = find(trak, &[b"mdia", b"minf", b"stbl"]).unwrap_or_default();
    fill(&mut part, table, file)?;
    Ok(part)
}

/// What the edit list takes off the times: the sound an encoder adds in
/// front, or the wait for a picture that is shown before it is complete. A
/// list that cuts the video into parts is not followed.
fn shift(trak: &[u8], scale: u32, movie: u32) -> i64 {
    let read = || {
        let (version, _, mut at) = full(find(trak, &[b"edts", b"elst"])?)?;
        let mut wait = 0;
        for _ in 0..at.u32()?.min(16) {
            let lasts = at.either(version != 1)?;
            let from = if version == 1 {
                at.u64()?.cast_signed()
            } else {
                i64::from(at.u32()?.cast_signed())
            };
            at.skip(4);
            if from >= 0 {
                return Some(from.saturating_sub(wait));
            }
            let ticks = u128::from(lasts) * u128::from(scale) / u128::from(movie.max(1));
            wait = i64::try_from(ticks).ok()?;
        }
        None
    };
    read().unwrap_or(0)
}

/// Entries of a table, each a count and a number that goes for so many
/// samples.
struct Runs<'a> {
    fields: Fields<'a>,
    left: u32,
    value: u32,
}

impl Runs<'_> {
    fn of(body: Option<&[u8]>) -> Runs<'_> {
        let fields = body.and_then(full).map(|(_, _, mut at)| {
            at.skip(4);
            at
        });
        Runs {
            fields: fields.unwrap_or(Fields(&[])),
            left: 0,
            value: 0,
        }
    }

    /// The number of the next sample; the last one goes on past the end.
    fn next(&mut self) -> u32 {
        while self.left == 0 {
            let (Some(count), Some(value)) = (self.fields.u32(), self.fields.u32()) else {
                return self.value;
            };
            (self.left, self.value) = (count, value);
        }
        self.left -= 1;
        self.value
    }
}

/// The sizes of the samples.
enum Sizes<'a> {
    Same(u32),
    Each(Fields<'a>),
    /// In fields of 4, 8 or 16 bits.
    Small(Fields<'a>, u8, Option<u8>),
}

impl<'a> Sizes<'a> {
    fn of(table: &'a [u8]) -> Option<(Self, usize)> {
        if let Some(body) = find(table, &[b"stsz"]) {
            let (_, _, mut at) = full(body)?;
            let (same, count) = (at.u32()?, at.u32()? as usize);
            return Some(match same {
                0 => (Self::Each(at), count),
                same => (Self::Same(same), count),
            });
        }
        let (_, _, mut at) = full(find(table, &[b"stz2"])?)?;
        let (bits, count) = (at.u32()? as u8, at.u32()? as usize);
        matches!(bits, 4 | 8 | 16).then_some((Self::Small(at, bits, None), count))
    }

    fn next(&mut self) -> Option<u32> {
        match self {
            Self::Same(size) => Some(*size),
            Self::Each(at) => at.u32(),
            Self::Small(at, 16, _) => at.u16().map(u32::from),
            Self::Small(at, 8, _) => at.u8().map(u32::from),
            Self::Small(at, _, half) => {
                if let Some(low) = half.take() {
                    return Some(low.into());
                }
                let both = at.u8()?;
                *half = Some(both & 15);
                Some((both >> 4).into())
            }
        }
    }
}

/// Where the chunks of samples are, and how many samples each has.
struct Chunks<'a> {
    places: Fields<'a>,
    short: bool,
    runs: Fields<'a>,
    /// How many samples the chunks have now, and from which chunk on that is
    /// something else.
    each: u32,
    until: u32,
    after: u32,
    number: u32,
}

impl<'a> Chunks<'a> {
    fn of(table: &'a [u8]) -> Option<Self> {
        let short = find(table, &[b"stco"]);
        let (_, _, mut places) = full(short.or_else(|| find(table, &[b"co64"]))?)?;
        let (_, _, mut runs) = full(find(table, &[b"stsc"])?)?;
        places.skip(4);
        runs.skip(4);
        let until = runs.u32()?;
        let after = runs.u32()?;
        runs.skip(4);
        let mut chunks = Self {
            places,
            short: short.is_some(),
            runs,
            each: after,
            until,
            after,
            number: 0,
        };
        chunks.turn_over();
        Some(chunks)
    }

    fn turn_over(&mut self) {
        self.each = self.after;
        match (self.runs.u32(), self.runs.u32()) {
            (Some(until), Some(after)) => (self.until, self.after) = (until, after),
            _ => self.until = u32::MAX,
        }
        self.runs.skip(4);
    }

    /// The next chunk: where it is and how many samples it has.
    fn next(&mut self) -> Option<(u64, u32)> {
        let place = self.places.either(self.short)?;
        self.number = self.number.checked_add(1)?;
        while self.number >= self.until && self.until != u32::MAX {
            self.turn_over();
        }
        Some((place, self.each))
    }
}

/// The samples of a table. One that says less than it should gives the
/// samples it does say; one that lies outside the file ends them.
fn fill(part: &mut Part, table: &[u8], file: &VideoFile) -> Result<(), VideoError> {
    let (Some((mut sizes, count)), Some(mut chunks)) = (Sizes::of(table), Chunks::of(table)) else {
        return Ok(());
    };
    if count > MAX_SAMPLES {
        return Err(VideoError::Unsupported);
    }
    let mut lasts = Runs::of(find(table, &[b"stts"]));
    let mut later = Runs::of(find(table, &[b"ctts"]));
    let keys = find(table, &[b"stss"]).and_then(full);
    let mut keys = keys.map(|(_, _, mut at)| {
        at.skip(4);
        at
    });
    let mut key = keys.as_mut().and_then(Fields::u32);
    let mut time = part.shift.saturating_neg();
    while part.samples.len() < count {
        let Some((mut at, many)) = chunks.next() else {
            return Ok(());
        };
        for _ in 0..many {
            if part.samples.len() == count {
                return Ok(());
            }
            let Some(len) = sizes.next() else {
                return Ok(());
            };
            let end = at.saturating_add(len.into());
            if end > file.len() {
                return Ok(());
            }
            let number = part.samples.len() + 1;
            while key.is_some_and(|k| (k as usize) < number) {
                key = keys.as_mut().and_then(Fields::u32);
            }
            // An old writer's times go below zero as this one's do, in a
            // field that says it has no sign.
            let shown = time.saturating_add(i64::from(later.next().cast_signed()));
            part.samples.push(Sample {
                at,
                len,
                key: keys.is_none() || key == u32::try_from(number).ok(),
                time: shown,
            });
            part.last = lasts.next();
            time = time.saturating_add(part.last.into());
            at = end;
        }
    }
    Ok(())
}
