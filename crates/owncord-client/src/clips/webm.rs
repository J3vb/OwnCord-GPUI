//! The parts of a WebM that its sound needs (RFC 8794, RFC 9559), so that
//! nothing else in the file reaches the reader: tags alone can take far more
//! memory there than they do in the file.

use super::decode::ClipError;

/// What every EBML file starts with, the ID of its header.
pub(crate) const EBML: u32 = 0x1A45_DFA3;
pub(crate) const SEGMENT: u32 = 0x1853_8067;
pub(crate) const INFO: u32 = 0x1549_A966;
pub(crate) const TRACKS: u32 = 0x1654_AE6B;
pub(crate) const CLUSTER: u32 = 0x1F43_B675;

/// The head of a segment that ends where the file does.
pub(crate) const OPEN_SEGMENT: [u8; 12] = [
    0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
];

/// Whether `file` is a WebM, or a Matroska file.
pub(crate) fn is_webm(file: &[u8]) -> bool {
    file.starts_with(&EBML.to_be_bytes())
}

/// `file` with only its header, what it says about itself and its tracks, and
/// everything from its first cluster on. In that order, wherever they were.
pub(super) fn sound_only(mut file: Vec<u8>) -> Result<Vec<u8>, ClipError> {
    let header = Element::at(&file, 0).ok_or(ClipError::Unsupported)?;
    let header_end = header.end.ok_or(ClipError::Unsupported)?;
    let segment = Element::at(&file, header_end).ok_or(ClipError::Unsupported)?;
    if header.id != EBML || segment.id != SEGMENT {
        return Err(ClipError::Unsupported);
    }
    let (mut info, mut tracks, mut cluster) = (None, None, None);
    let mut at = segment.data;
    while let Some(element) = Element::at(&file, at) {
        // Only a cluster written while it was recorded leaves its end open.
        let end = match element.end {
            None if element.id == CLUSTER => file.len(),
            end => end.ok_or(ClipError::Unsupported)?,
        };
        let part = match element.id {
            INFO => &mut info,
            TRACKS => &mut tracks,
            CLUSTER => &mut cluster,
            _ => &mut None,
        };
        part.get_or_insert(at..end);
        if info.is_some() && tracks.is_some() && cluster.is_some() {
            break;
        }
        at = end;
    }
    let (Some(info), Some(tracks), Some(cluster)) = (info, tracks, cluster) else {
        return Err(ClipError::Unsupported);
    };
    let part = |range| file.get(range).ok_or(ClipError::Unsupported);
    let head = [
        part(0..header_end)?,
        &OPEN_SEGMENT,
        part(info)?,
        part(tracks)?,
    ]
    .concat();
    file.splice(..cluster.start, head);
    Ok(file)
}

/// The head of an element.
pub(crate) struct Element {
    pub(crate) id: u32,
    /// Where its contents start.
    pub(crate) data: usize,
    /// Where they end, unless the file leaves that open.
    pub(crate) end: Option<usize>,
}

impl Element {
    /// The element at `at`; `None` where there is none, or not all of its
    /// head.
    pub(crate) fn at(file: &[u8], at: usize) -> Option<Self> {
        let first = *file.get(at)?;
        let id_len = first.leading_zeros() as usize + 1;
        let size_at = at.checked_add(id_len)?;
        let id = file.get(at..size_at).filter(|id| id.len() <= 4)?;
        let id = id.iter().fold(0, |id, b| id << 8 | u32::from(*b));

        let first = *file.get(size_at)?;
        let size_len = first.leading_zeros() as usize + 1;
        let data = size_at.checked_add(size_len)?;
        let size = file.get(size_at..data).filter(|size| size.len() <= 8)?;
        let size = size.iter().fold(0, |size, b| size << 8 | u64::from(*b));
        // The bit that says how long the number is does not count.
        let most = (1_u64 << (7 * size_len)) - 1;
        let size = size & most;
        let end = match usize::try_from(size) {
            Ok(size) if (size as u64) < most => Some(data.checked_add(size)?),
            _ => None,
        };
        Some(Self { id, data, end })
    }
}
