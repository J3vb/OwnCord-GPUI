//! How a photo is turned, the one thing of its Exif data that is kept.

/// What stands before the data in a JPEG, and in some WebPs.
pub(super) const PREFIX: &[u8] = b"Exif\0\0";

/// The tag that says how the picture is turned.
const ORIENTATION: u16 = 0x0112;

/// Numbers in the byte order that Exif data states for itself.
struct Reader<'a> {
    data: &'a [u8],
    little: bool,
}

impl Reader<'_> {
    fn u16(&self, at: usize) -> Option<u16> {
        let b = *self.data.get(at..)?.first_chunk()?;
        Some(if self.little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let b = *self.data.get(at..)?.first_chunk()?;
        Some(if self.little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }
}

/// How the picture that has the Exif `data` is turned; `None` when it stands
/// as it is stored.
fn turn(data: &[u8]) -> Option<u8> {
    let data = data.strip_prefix(PREFIX).unwrap_or(data);
    let little = match data.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let r = Reader { data, little };
    let first = usize::try_from(r.u32(4)?).ok()?;
    let count = usize::from(r.u16(first)?);
    let entry = (0..count)
        .map(|n| first.saturating_add(2 + n * 12))
        .find(|at| r.u16(*at) == Some(ORIENTATION))?;
    let value = u8::try_from(r.u16(entry.checked_add(8)?)?).ok()?;
    (2..=8).contains(&value).then_some(value)
}

/// Exif data that says how the picture that has the Exif `data` is turned,
/// and nothing else; `None` when it stands as it is stored.
pub(super) fn only_turn(data: &[u8]) -> Option<Vec<u8>> {
    let turn = turn(data)?;
    let mut out = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
    out.extend([turn, 0, 0, 0, 0, 0, 0]);
    Some(out)
}

/// Exif data without anything in it.
pub(super) const EMPTY: &[u8] = b"MM\0*\0\0\0\x08\0\0\0\0\0\0";
