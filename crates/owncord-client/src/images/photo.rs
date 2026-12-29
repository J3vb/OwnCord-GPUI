//! Takes the place, the camera's data and what else a camera adds out of a
//! photo before it goes up (D-592). The picture is not encoded again: its
//! bytes stay as they are, and so does the way it is turned.
//!
//! A damaged photo is cleaned as far as it can be read. The current client
//! (J3vb/OwnCord, `Client/src/lib/media/photo/`) does the same.

mod exif;
mod heif;
mod jpeg;
mod png;
mod webp;
mod xmp;

use std::io::{self, Read as _};
use std::path::Path;

/// The largest photo that is cleaned: it is held in memory for it.
const MAX_BYTES: u64 = 256 * 1024 * 1024;

/// How much of a file says whether it is a photo.
const HEAD: usize = 256;

type Clean = fn(&[u8]) -> Vec<u8>;

/// How the photo that starts with `head` is cleaned; `None` for another file.
fn cleaner(head: &[u8]) -> Option<Clean> {
    if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(jpeg::clean)
    } else if head.starts_with(png::SIGNATURE) {
        Some(png::clean)
    } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        Some(webp::clean)
    } else if heif::is_heif(head) {
        Some(heif::clean)
    } else {
        None
    }
}

/// Whether `bytes` are a photo that [`cleaned`] knows.
pub(crate) fn is_photo(bytes: &[u8]) -> bool {
    cleaner(bytes.get(..HEAD).unwrap_or(bytes)).is_some()
}

/// The photo in `bytes` without that data; `None` when it is no photo.
/// Works in place: call it off the UI thread.
pub(crate) fn cleaned(bytes: &[u8]) -> Option<Vec<u8>> {
    let head = bytes.get(..HEAD).unwrap_or(bytes);
    cleaner(head).map(|clean| clean(bytes))
}

/// The photo at `path`, which is a regular file, without that data; `None`
/// when it is no photo, or one over 256 MiB. Works in place: call it off the
/// UI thread.
pub(crate) fn cleaned_file(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut file = std::fs::File::open(path)?;
    if file.metadata()?.len() > MAX_BYTES {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.by_ref().take(HEAD as u64).read_to_end(&mut bytes)?;
    let Some(clean) = cleaner(&bytes) else {
        return Ok(None);
    };
    file.take(MAX_BYTES).read_to_end(&mut bytes)?;
    Ok(Some(clean(&bytes)))
}

#[cfg(test)]
mod tests;
