//! The samples of a video written in fragments, as a recorder does: each
//! `moof` box says what the data next to it holds.

use super::boxes::{Boxes, Fields, find, full};
use super::{Index, MAX_SAMPLES, Part, Sample};
use crate::videos::VideoError;
use crate::videos::file::VideoFile;

/// The bit of a sample's flags that says decoding cannot start at it.
const NOT_A_KEY: u32 = 0x1_0000;

/// What the samples of a track are unless their fragment says otherwise.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Defaults {
    track: u32,
    lasts: u32,
    size: u32,
    flags: u32,
}

/// The defaults in an `mvex` box.
pub(super) fn defaults(mvex: &[u8]) -> Vec<Defaults> {
    let one = |body| {
        let (_, _, mut at) = full(body)?;
        let track = at.u32()?;
        at.skip(4);
        Some(Defaults {
            track,
            lasts: at.u32()?,
            size: at.u32()?,
            flags: at.u32()?,
        })
    };
    Boxes(mvex)
        .filter(|(name, _)| name == b"trex")
        .filter_map(|(_, body)| one(body))
        .take(64)
        .collect()
}

/// Whether a `moof` box starts at `at`: the name alone may be in a picture too.
pub(super) fn is_moof(file: &VideoFile, at: u64) -> Result<bool, VideoError> {
    if file.len().saturating_sub(at) < 16 {
        return Ok(false);
    }
    let head = file.read(at, 16)?;
    Ok(head.get(4..8) == Some(b"moof") && head.get(12..) == Some(b"mfhd"))
}

/// Whether `moof` says itself when its samples are shown, not only that they
/// follow those before it.
pub(super) fn says_when(moof: &[u8]) -> bool {
    let mut tracks = Boxes(moof).filter(|(name, _)| name == b"traf");
    tracks.all(|(_, traf)| find(traf, &[b"tfdt"]).is_some())
}

/// Adds the samples of the `moof` box at `start`.
pub(super) fn add(moof: &[u8], start: u64, file: &VideoFile, index: &mut Index) {
    let mut end = start;
    for (_, traf) in Boxes(moof).filter(|(name, _)| name == b"traf") {
        end = track(traf, (start, end), file, index).unwrap_or(end);
    }
}

/// One track of the fragment at `start`; the data of the one before it ended
/// at `before`. Gives where its own ended.
fn track(
    traf: &[u8],
    (start, before): (u64, u64),
    file: &VideoFile,
    index: &mut Index,
) -> Option<u64> {
    let (_, flags, mut at) = full(find(traf, &[b"tfhd"])?)?;
    let id = at.u32()?;
    let known = index.defaults.iter().find(|d| d.track == id);
    let mut own = known.copied().unwrap_or_default();
    let has = |bit: u32| flags & bit != 0;
    let base = if has(1) {
        at.u64()?
    } else if has(0x2_0000) {
        start
    } else {
        before
    };
    if has(2) {
        at.skip(4);
    }
    if has(8) {
        own.lasts = at.u32()?;
    }
    if has(0x10) {
        own.size = at.u32()?;
    }
    if has(0x20) {
        own.flags = at.u32()?;
    }
    let part = index.track(id)?;
    if let Some((version, _, mut at)) = find(traf, &[b"tfdt"]).and_then(full) {
        part.next = at.either(version != 1)?.try_into().ok()?;
    }
    let mut end = base;
    for (_, body) in Boxes(traf).filter(|(name, _)| name == b"trun") {
        end = run(body, own, (base, end), file, part)?;
    }
    Some(end)
}

/// One run of samples whose data is in one piece.
fn run(
    body: &[u8],
    own: Defaults,
    (base, before): (u64, u64),
    file: &VideoFile,
    part: &mut Part,
) -> Option<u64> {
    let (_, flags, mut at) = full(body)?;
    let count = at.u32()?;
    let has = |bit: u32| flags & bit != 0;
    let mut place = before;
    if has(1) {
        place = base.checked_add_signed(i64::from(at.u32()?.cast_signed()))?;
    }
    let first = if has(4) { Some(at.u32()?) } else { None };
    let field = |at: &mut Fields<'_>, bit, own| if has(bit) { at.u32() } else { Some(own) };
    for ix in 0..count {
        let lasts = field(&mut at, 0x100, own.lasts)?;
        let len = field(&mut at, 0x200, own.size)?;
        let kind = field(&mut at, 0x400, own.flags)?;
        let later = field(&mut at, 0x800, 0)?.cast_signed();
        let end = place.checked_add(len.into())?;
        if end > file.len() || part.samples.len() == MAX_SAMPLES {
            return None;
        }
        let kind = first.filter(|_| ix == 0).unwrap_or(kind);
        let time = part.next.saturating_sub(part.shift);
        part.samples.push(Sample {
            at: place,
            len,
            key: kind & NOT_A_KEY == 0,
            time: time.saturating_add(later.into()),
        });
        part.last = lasts;
        part.next = part.next.saturating_add(lasts.into());
        place = end;
    }
    Some(place)
}
