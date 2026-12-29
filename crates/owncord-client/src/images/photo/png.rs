//! A PNG without the place and the camera's data. It is a row of chunks,
//! each with a checksum.

use super::exif;

pub(super) const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

pub(super) fn clean(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(SIGNATURE);
    let mut at = SIGNATURE.len();
    while let Some((size, rest)) = bytes.get(at..).and_then(|r| r.split_first_chunk::<4>()) {
        let size = u32::from_be_bytes(*size) as usize;
        // Its size, name, data and checksum.
        let next = at.saturating_add(size).saturating_add(12).min(bytes.len());
        let name = rest.get(..4).unwrap_or_default();
        let data = bytes.get(at + 8..next).unwrap_or_default();
        let data = data.get(..size).unwrap_or(data);
        if !holds_details(name, data) {
            out.extend_from_slice(bytes.get(at..next).unwrap_or_default());
        } else if name == b"eXIf"
            && let Some(turn) = exif::only_turn(data)
        {
            chunk(*b"eXIf", &turn, &mut out);
        }
        at = next;
        if name == b"IEND" {
            break;
        }
    }
    out
}

fn holds_details(name: &[u8], data: &[u8]) -> bool {
    match name {
        // The last one says who made and changed the picture, and where.
        b"eXIf" | b"caBX" => true,
        b"iTXt" | b"tEXt" | b"zTXt" => {
            let named: [&[u8]; 3] = [b"XML:com.adobe.xmp\0", b"Raw profile type ", b"exif:"];
            named.iter().any(|n| data.starts_with(n))
        }
        _ => false,
    }
}

fn chunk(name: [u8; 4], data: &[u8], out: &mut Vec<u8>) {
    let Ok(size) = u32::try_from(data.len()) else {
        return;
    };
    let mut sum = crc32fast::Hasher::new();
    sum.update(&name);
    sum.update(data);
    out.extend(size.to_be_bytes());
    out.extend(name);
    out.extend(data);
    out.extend(sum.finalize().to_be_bytes());
}
