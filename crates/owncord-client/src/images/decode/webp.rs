//! What a WebP states about its parts, read before it is decoded (IMG-3).

/// A part of a WebP.
struct Chunk<'a> {
    name: &'a [u8],
    /// Cut off where the file ends.
    data: &'a [u8],
    /// Whether the decoder would make room for more than the file holds: it
    /// reads metadata in one piece, by the size that is stated.
    too_long: bool,
    /// Where the next one starts.
    next: usize,
}

/// The chunk at `at`.
fn chunk(bytes: &[u8], at: usize) -> Option<Chunk<'_>> {
    let (name, rest) = bytes.get(at..)?.split_at_checked(4)?;
    let (size, rest) = rest.split_first_chunk::<4>()?;
    let size = u32::from_le_bytes(*size) as usize;
    let data = rest.get(..size).unwrap_or(rest);
    let start = at + 8;
    Some(Chunk {
        name,
        data,
        too_long: data.len() < size && matches!(name, b"ICCP" | b"EXIF" | b"XMP "),
        next: start.saturating_add(size).saturating_add(size & 1),
    })
}

/// A width and a height from `at` on: 24 bits each, little-endian, stored
/// less one.
fn sides24(bytes: &[u8], at: usize) -> Option<(u32, u32)> {
    let &[a, b, c, d, e, f] = bytes.get(at..)?.first_chunk()?;
    let side = |low, mid, high| u32::from_le_bytes([low, mid, high, 0]) + 1;
    Some((side(a, b, c), side(d, e, f)))
}

/// The size a VP8 or VP8L bitstream states for itself.
fn bitstream_size(name: &[u8], data: &[u8]) -> Option<(u32, u32)> {
    if name == b"VP8 " {
        let &[a, b, c, d] = data.get(6..)?.first_chunk()?;
        let side = |lo, hi| u32::from(u16::from_le_bytes([lo, hi]) & 0x3FFF);
        Some((side(a, b), side(c, d)))
    } else {
        let bits = u32::from_le_bytes(*data.get(1..)?.first_chunk()?);
        Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
    }
}

/// Whether every bitstream of a WebP has the size its container declares,
/// which is the size the limits are checked against, and its metadata is
/// whole. Only the extended form (`VP8X`) declares a size apart from the
/// bitstream, and has metadata.
pub(super) fn frames_agree(bytes: &[u8]) -> bool {
    let Some(first) = chunk(bytes, 12).filter(|c| c.name == b"VP8X") else {
        return true;
    };
    let Some(canvas) = sides24(first.data, 4) else {
        return false;
    };
    let mut at = first.next;
    while let Some(Chunk {
        name,
        data,
        too_long,
        next,
    }) = chunk(bytes, at)
    {
        match name {
            _ if too_long => return false,
            b"VP8 " | b"VP8L" if bitstream_size(name, data) != Some(canvas) => return false,
            // A whole frame always has an even length.
            b"ANMF" if data.len() % 2 != 0 || !anmf_agrees(data) => return false,
            _ => {}
        }
        at = next;
    }
    true
}

/// [`frames_agree`] for one animation frame: a bitstream, or alpha and
/// then a lossy bitstream. What follows them may be metadata.
fn anmf_agrees(data: &[u8]) -> bool {
    let Some(frame) = sides24(data, 6) else {
        return false;
    };
    let Some(mut picture) = chunk(data, 16) else {
        return false;
    };
    if picture.name == b"ALPH" {
        match chunk(data, picture.next).filter(|c| c.name == b"VP8 ") {
            Some(lossy) => picture = lossy,
            None => return false,
        }
    }
    let mut at = picture.next;
    while let Some(rest) = chunk(data, at) {
        if rest.too_long {
            return false;
        }
        at = rest.next;
    }
    matches!(picture.name, b"VP8 " | b"VP8L")
        && bitstream_size(picture.name, picture.data) == Some(frame)
}
