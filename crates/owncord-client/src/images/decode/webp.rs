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
    let header = bytes.get(at..at.checked_add(8)?)?;
    let (name, size) = header.split_at(4);
    let size = u32::from_le_bytes(size.try_into().ok()?) as usize;
    let start = at + 8;
    let data = &bytes[start..start.saturating_add(size).min(bytes.len())];
    Some(Chunk {
        name,
        data,
        too_long: data.len() < size && matches!(name, b"ICCP" | b"EXIF" | b"XMP "),
        next: start.saturating_add(size).saturating_add(size & 1),
    })
}

/// A 24-bit little-endian size stored less one.
fn size24(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]) + 1
}

/// The size a VP8 or VP8L bitstream states for itself.
fn bitstream_size(name: &[u8], data: &[u8]) -> Option<(u32, u32)> {
    if name == b"VP8 " {
        let d = data.get(6..10)?;
        let side = |lo, hi| u32::from(u16::from_le_bytes([lo, hi]) & 0x3FFF);
        Some((side(d[0], d[1]), side(d[2], d[3])))
    } else {
        let bits = u32::from_le_bytes(data.get(1..5)?.try_into().ok()?);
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
    let Some(sides) = first.data.get(4..10) else {
        return false;
    };
    let canvas = (size24(&sides[..3]), size24(&sides[3..]));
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
    let Some(sides) = data.get(6..12) else {
        return false;
    };
    let frame = (size24(&sides[..3]), size24(&sides[3..]));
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
