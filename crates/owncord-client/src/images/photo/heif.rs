//! A HEIC or AVIF without the place and the camera's data. It is a tree of
//! boxes that state where the parts of the picture are in the file, so the
//! data is written over and nothing moves. How the picture is turned is not
//! in its Exif data.

use std::ops::Range;

use super::{exif, xmp};

/// The kinds of file (brands) that hold a picture in this form.
const BRANDS: [&[u8; 4]; 10] = [
    b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"mif1", b"msf1", b"avif", b"avis",
];

/// The outer boxes a picture is made of. Others hold a phone's short video of
/// the moment, or who made the picture.
const OUTER: [&[u8]; 8] = [
    b"ftyp", b"meta", b"mdat", b"moov", b"moof", b"mfra", b"free", b"skip",
];

pub(super) fn is_heif(head: &[u8]) -> bool {
    let Some(first) = boxes(head, 0..head.len()).into_iter().next() else {
        return false;
    };
    let brands = head.get(first.body).unwrap_or_default();
    first.name == b"ftyp" && brands.as_chunks().0.iter().any(|b| BRANDS.contains(&b))
}

struct Part<'a> {
    name: &'a [u8],
    name_at: usize,
    body: Range<usize>,
}

/// The boxes within `range`.
fn boxes(bytes: &[u8], range: Range<usize>) -> Vec<Part<'_>> {
    let (mut all, mut at) = (Vec::new(), range.start);
    while let Some(name) = bytes.get(at + 4..at + 8).filter(|_| at + 8 <= range.end) {
        let (start, size) = match Field(bytes, at).number(4) {
            // `0`: up to the end.
            Some(0) => (at + 8, range.end - at),
            Some(1) => (at + 16, Field(bytes, at + 8).number(8).unwrap_or(0)),
            Some(n) => (at + 8, n),
            None => break,
        };
        let end = at.saturating_add(size).min(range.end);
        if end < start {
            break;
        }
        all.push(Part {
            name,
            name_at: at + 4,
            body: start..end,
        });
        at = end;
    }
    all
}

/// Reads the fields of a box, one after the other.
struct Field<'a>(&'a [u8], usize);

impl Field<'_> {
    /// The next number, of `size` bytes: `0` when it has none.
    fn number(&mut self, size: usize) -> Option<usize> {
        let bytes = self.0.get(self.1..)?.get(..size)?;
        self.1 += size;
        let n = bytes.iter().fold(0u64, |n, b| (n << 8) | u64::from(*b));
        usize::try_from(n).ok()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Exif,
    Xmp,
}

pub(super) fn clean(bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for part in boxes(bytes, 0..bytes.len()) {
        if part.name == b"meta" {
            for (kind, places) in details(bytes, part.body) {
                write_over(kind, &places, &mut out);
            }
        } else if part.name == b"moov" {
            clean_movie(bytes, part.body, false, &mut out);
        } else if !OUTER.contains(&part.name) {
            empty(&part, &mut out);
        }
    }
    out
}

/// A picture that moves has the boxes of a video, with what its camera
/// added in those named here. `track`: `movie` is one of its tracks.
fn clean_movie(bytes: &[u8], movie: Range<usize>, track: bool, out: &mut [u8]) {
    for part in boxes(bytes, movie) {
        match part.name {
            b"trak" if !track => clean_movie(bytes, part.body, true, out),
            b"udta" | b"meta" | b"uuid" => empty(&part, out),
            _ => {}
        }
    }
}

/// Makes the box free space.
fn empty(part: &Part<'_>, out: &mut [u8]) {
    if let Some(name) = out.get_mut(part.name_at..part.name_at + 4) {
        name.copy_from_slice(b"free");
    }
    if let Some(body) = out.get_mut(part.body.clone()) {
        body.fill(0);
    }
}

/// Where the Exif data and the XMP text of the picture are, by what its
/// `meta` box says.
fn details(bytes: &[u8], meta: Range<usize>) -> Vec<(Kind, Vec<Range<usize>>)> {
    let inner = boxes(bytes, meta.start.saturating_add(4)..meta.end);
    let body = |name: &[u8]| {
        let part = inner.iter().find(|p| p.name == name);
        part.map(|p| p.body.clone())
    };
    let (Some(infos), Some(places)) = (body(b"iinf"), body(b"iloc")) else {
        return Vec::new();
    };
    let kinds = kinds(bytes, infos);
    let data = body(b"idat").unwrap_or_default();
    let mut found = Vec::new();
    // What was read before a damaged place counts.
    let _ = locations(bytes, places, &data, |item, places| {
        if let Some((_, kind)) = kinds.iter().find(|(i, _)| *i == item) {
            found.push((*kind, places));
        }
    });
    found
}

/// The items that are Exif data or XMP text.
fn kinds(bytes: &[u8], infos: Range<usize>) -> Vec<(usize, Kind)> {
    let long = bytes.get(infos.start).is_some_and(|v| *v > 0);
    let first = infos.start.saturating_add(if long { 8 } else { 6 });
    let entries = boxes(bytes, first..infos.end);
    let kind = |entry: Part<'_>| {
        let version = *bytes.get(entry.body.start)?;
        let mut f = Field(bytes, entry.body.start + 4);
        let item = f.number(if version > 2 { 4 } else { 2 })?;
        let rest = bytes.get(f.1 + 2..entry.body.end)?;
        let kind = match rest.get(..4)? {
            b"Exif" => Kind::Exif,
            b"mime" => {
                let mut texts = rest.get(4..)?.split(|b| *b == 0).skip(1);
                (texts.next()? == b"application/rdf+xml").then_some(Kind::Xmp)?
            }
            _ => return None,
        };
        Some((item, kind))
    };
    entries.into_iter().filter_map(kind).collect()
}

/// Calls `each` with every item and where its data is.
fn locations(
    bytes: &[u8],
    places: Range<usize>,
    data: &Range<usize>,
    mut each: impl FnMut(usize, Vec<Range<usize>>),
) -> Option<()> {
    let mut f = Field(bytes.get(..places.end)?, places.start);
    let version = f.number(1)?;
    f.1 += 3;
    let sizes = f.number(2)?;
    let [offset_size, length_size, base_size, index_size] =
        [12, 8, 4, 0].map(|shift| (sizes >> shift) & 0xF);
    let index_size = if version > 0 { index_size } else { 0 };
    let wide = if version > 1 { 4 } else { 2 };
    for _ in 0..f.number(wide)? {
        let item = f.number(wide)?;
        let method = if version > 0 { f.number(2)? & 0xF } else { 0 };
        f.1 += 2;
        let base = f.number(base_size)?;
        let room = match method {
            0 => 0..bytes.len(),
            1 => data.clone(),
            _ => 0..0,
        };
        let mut found = Vec::new();
        for _ in 0..f.number(2)? {
            f.number(index_size)?;
            let offset = f.number(offset_size)?;
            let length = f.number(length_size)?;
            let from = room.start.saturating_add(base).saturating_add(offset);
            // `0`: all there is.
            let to = match length {
                0 => room.end,
                n => from.saturating_add(n).min(room.end),
            };
            found.push(from..to);
        }
        each(item, found);
    }
    Some(())
}

fn write_over(kind: Kind, places: &[Range<usize>], out: &mut [u8]) {
    if let ([place], Kind::Xmp) = (places, kind)
        && let Some(text) = out.get_mut(place.clone())
    {
        let kept = xmp::only_gain_map(text);
        text.copy_from_slice(&kept);
        return;
    }
    for place in places {
        if let Some(data) = out.get_mut(place.clone()) {
            data.fill(if kind == Kind::Xmp { b' ' } else { 0 });
        }
    }
    // Four zeros before it say that it starts right after them.
    if let (Kind::Exif, Some(place)) = (kind, places.first())
        && let Some(data) = out.get_mut(place.clone()).and_then(|d| d.get_mut(4..))
        && let Some(start) = data.get_mut(..exif::EMPTY.len())
    {
        start.copy_from_slice(exif::EMPTY);
    }
}
