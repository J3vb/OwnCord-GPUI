//! A JPEG without what its camera added. It is a row of segments; those that
//! the picture needs are kept, by name.

use super::{exif, xmp};

/// What an XMP segment starts with.
const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// The index of the pictures that follow the first one in the file.
const INDEX: &[u8] = b"MPF\0";

const START: u8 = 0xD8;
const END: u8 = 0xD9;
const SCAN: u8 = 0xDA;
const APP0: u8 = 0xE0;
const APP1: u8 = 0xE1;
const APP2: u8 = 0xE2;
const APP14: u8 = 0xEE;
const APP15: u8 = 0xEF;
const COMMENT: u8 = 0xFE;

/// A marker, with its segment if it has one.
struct Segment<'a> {
    at: usize,
    code: u8,
    /// `None` for a marker without a segment. Cut off where the file ends.
    body: Option<&'a [u8]>,
    /// Where it ends.
    end: usize,
}

/// The first marker from `from` on. What stands before it is picture data.
fn segment(bytes: &[u8], from: usize) -> Option<Segment<'_>> {
    let pairs = bytes.get(from..)?.windows(2);
    let at = from + pairs.into_iter().position(is_marker)?;
    let code = *bytes.get(at + 1)?;
    let start = at + 4;
    let size = bytes
        .get(at + 2..start)
        .and_then(|s| s.first_chunk())
        .map(|s| usize::from(u16::from_be_bytes(*s)));
    let alone = matches!(code, 0x01 | 0xD0..=END);
    let Some(size) = size.filter(|s| !alone && *s >= 2) else {
        return Some(Segment {
            at,
            code,
            body: None,
            end: at + 2,
        });
    };
    let end = (at + 2 + size).min(bytes.len());
    Some(Segment {
        at,
        code,
        body: bytes.get(start..end),
        end,
    })
}

/// Whether two bytes are a marker: a `0` after `FF` stands for `FF` in
/// picture data, and a second `FF` fills up.
fn is_marker(pair: &[u8]) -> bool {
    matches!(pair, [0xFF, code] if !matches!(code, 0x00 | 0xFF))
}

/// Whether the file states where further pictures are, such as an HDR gain
/// map.
fn has_index(bytes: &[u8]) -> bool {
    let mut at = 2;
    while let Some(s) = segment(bytes, at).filter(|s| !matches!(s.code, SCAN | END)) {
        if s.code == APP2 && s.body.is_some_and(|b| b.starts_with(INDEX)) {
            return true;
        }
        at = s.end;
    }
    false
}

pub(super) fn clean(bytes: &[u8]) -> Vec<u8> {
    let indexed = has_index(bytes);
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = picture(bytes, indexed, &mut out);
    // The pictures of the index follow, sometimes after zeros. What else
    // follows (a phone's short video of the moment) is left out.
    if !indexed {
        return out;
    }
    loop {
        let rest = bytes.get(at..).unwrap_or_default();
        let gap = rest.iter().take_while(|b| **b == 0).count();
        let Some(next) = rest.get(gap..).filter(|r| r.starts_with(&[0xFF, START])) else {
            return out;
        };
        out.resize(out.len() + gap, 0);
        at += gap + picture(next, true, &mut out);
    }
}

/// Writes the picture at the start of `bytes` and gives its length.
/// `indexed`: a segment that goes keeps its room, so that the index stays
/// right.
fn picture(bytes: &[u8], indexed: bool, out: &mut Vec<u8>) -> usize {
    let copy = |from: usize, to: usize, out: &mut Vec<u8>| {
        out.extend_from_slice(bytes.get(from..to).unwrap_or_default());
    };
    let mut turned = false;
    copy(0, 2, out);
    let mut at = 2;
    while let Some(s) = segment(bytes, at) {
        copy(at, s.at, out);
        at = s.end;
        let Some(body) = s.body.filter(|b| !is_needed(s.code, b)) else {
            copy(s.at, s.end, out);
            if s.code == END {
                return at;
            }
            continue;
        };
        let mut left = Vec::new();
        if s.code == APP1 && !turned && body.starts_with(exif::PREFIX) {
            if let Some(turn) = exif::only_turn(body) {
                left = [exif::PREFIX, &turn].concat();
            }
            turned = true;
        }
        if indexed {
            if s.code == APP1
                && let Some(text) = body.strip_prefix(XMP)
            {
                left = [XMP, &xmp::only_gain_map(text)].concat();
            }
            left.resize(body.len(), 0);
        }
        if let Some(size) = u16::try_from(left.len() + 2).ok().filter(|s| *s > 2) {
            out.extend([0xFF, s.code]);
            out.extend(size.to_be_bytes());
            out.extend(left);
        } else if indexed {
            copy(s.at, s.end, out);
        }
    }
    // It ends too early.
    copy(at, bytes.len(), out);
    bytes.len()
}

/// Whether the picture needs the segment `code`: an application's segment
/// (APP0 to APP15) only if it is known to say how the picture is shown.
fn is_needed(code: u8, body: &[u8]) -> bool {
    let starts = |names: &[&[u8]]| names.iter().any(|n| body.starts_with(n));
    match code {
        APP0 => starts(&[b"JFIF\0", b"JFXX\0"]),
        APP2 => starts(&[b"ICC_PROFILE\0", INDEX, b"urn:iso:std:iso:ts:21496:-1\0"]),
        APP14 => starts(&[b"Adobe"]),
        APP0..=APP15 | COMMENT => false,
        _ => true,
    }
}
