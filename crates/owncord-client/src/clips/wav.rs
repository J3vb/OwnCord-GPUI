//! The parts of a WAV that its sound needs, so that nothing else in the file
//! reaches the reader: notes about the recording take far more memory there
//! than they do in the file.

use super::decode::ClipError;

/// The most a chunk that describes the sound may hold.
const MAX_DESCRIPTION: usize = 64 * 1024;

/// Whether `file` is a WAV, or another kind of RIFF file.
pub(super) fn is_wav(file: &[u8]) -> bool {
    file.starts_with(b"RIFF")
}

/// `file` with only the chunks that describe its sound, and everything from
/// the sound on.
pub(super) fn sound_only(mut file: Vec<u8>) -> Result<Vec<u8>, ClipError> {
    if file.get(8..12) != Some(b"WAVE") {
        return Err(ClipError::Unsupported);
    }
    // A size that says that the end is open.
    let mut head = b"RIFF\xFF\xFF\xFF\xFFWAVE".to_vec();
    let mut at = 12_usize;
    loop {
        let chunk = file.get(at..).unwrap_or_default();
        let (id, rest) = chunk
            .split_first_chunk::<4>()
            .ok_or(ClipError::Unsupported)?;
        if id == b"data" {
            break;
        }
        let (size, rest) = rest
            .split_first_chunk::<4>()
            .ok_or(ClipError::Unsupported)?;
        // A chunk of an odd size is followed by one more byte.
        let size = u32::from_le_bytes(*size) as usize;
        let size = size
            .checked_next_multiple_of(2)
            .ok_or(ClipError::Unsupported)?;
        if rest.len() < size {
            return Err(ClipError::Unsupported);
        }
        if matches!(id, b"fmt " | b"fact") {
            if head.len() + size > MAX_DESCRIPTION {
                return Err(ClipError::Unsupported);
            }
            head.extend_from_slice(chunk.get(..8 + size).ok_or(ClipError::Unsupported)?);
        }
        at += 8 + size;
    }
    file.splice(..at, head);
    Ok(file)
}
