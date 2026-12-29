//! A WebP without the place and the camera's data. It is a row of chunks in
//! one that holds them all.

use super::exif;

/// What the first chunk (`VP8X`) says is in the file.
const HAS_EXIF: u8 = 0x08;
const HAS_XMP: u8 = 0x04;

pub(super) fn clean(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(bytes.get(..12).unwrap_or(bytes));
    let stated = bytes.get(4..).and_then(|b| b.first_chunk());
    let end = stated.map_or(0, |s| u32::from_le_bytes(*s) as usize);
    // Nothing after it belongs to the picture.
    let bytes = bytes.get(..end.saturating_add(8)).unwrap_or(bytes);
    let (mut at, mut flags, mut turned) = (12, None, false);
    while let Some(name) = bytes.get(at..at + 4) {
        let size = bytes.get(at + 4..).and_then(|b| b.first_chunk());
        let size = size.map_or(0, |s| u32::from_le_bytes(*s) as usize);
        let next = at.saturating_add(8).saturating_add(size);
        let next = next.saturating_add(size & 1).min(bytes.len());
        let whole = bytes.get(at..next).unwrap_or_default();
        match name {
            b"EXIF" => {
                let turn = exif::only_turn(whole.get(8..).unwrap_or_default());
                if let Some(turn) = turn.filter(|_| !turned) {
                    out.extend_from_slice(b"EXIF\x1a\0\0\0");
                    out.extend(turn);
                    turned = true;
                }
            }
            b"XMP " | b"C2PA" => {}
            _ => {
                if name == b"VP8X" {
                    flags = Some(out.len() + 8);
                }
                out.extend_from_slice(whole);
            }
        }
        at = next;
    }
    if let Some(flags) = flags.and_then(|at| out.get_mut(at)) {
        *flags &= !(HAS_XMP | if turned { 0 } else { HAS_EXIF });
    }
    // A file that is cut off keeps stating the size it should have.
    let cut = end.saturating_add(8).saturating_sub(bytes.len());
    let size = u32::try_from(out.len().saturating_add(cut).saturating_sub(8));
    if let (Ok(size), Some(field)) = (size, out.get_mut(4..8)) {
        field.copy_from_slice(&size.to_le_bytes());
    }
    out
}
