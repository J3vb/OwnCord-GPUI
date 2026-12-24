//! The range of the brightness in a camera's pictures.

use windows::Win32::Media::MediaFoundation::{
    IMFMediaType, IMFSourceReader, MF_MT_SUBTYPE, MF_MT_VIDEO_NOMINAL_RANGE,
    MF_SOURCE_READER_CURRENT_TYPE_INDEX, MFNominalRange_0_255, MFVideoFormat_MJPG,
};
use windows::core::GUID;

use super::{VIDEO, guid};

/// The camera's type that is set, among its types.
#[expect(clippy::cast_sign_loss, reason = "the constant is a bit pattern")]
const CURRENT: u32 = MF_SOURCE_READER_CURRENT_TYPE_INDEX.0 as u32;

pub(super) fn number(media: &IMFMediaType, key: GUID) -> Option<u32> {
    // SAFETY: the id lives through the call.
    unsafe { media.GetUINT32(&raw const key) }.ok()
}

/// The range of the brightness, an `MFNominalRange`, when the type says it.
fn range(media: &IMFMediaType) -> Option<i32> {
    i32::try_from(number(media, MF_MT_VIDEO_NOMINAL_RANGE)?).ok()
}

/// Whether the brightness goes from 0 to 255, as in a JPEG. A type that does
/// not say it has the range of video.
pub(super) fn is_full(media: &IMFMediaType) -> bool {
    range(media) == Some(MFNominalRange_0_255.0)
}

/// The type of the pictures the reader gives.
pub(super) fn given(reader: &IMFSourceReader) -> Option<IMFMediaType> {
    // SAFETY: a plain call on a live reader.
    unsafe { reader.GetCurrentMediaType(VIDEO) }.ok()
}

/// Notes what the camera sends and what comes of it.
pub(super) fn note(reader: &IMFSourceReader, size: (u32, u32)) {
    let given = given(reader);
    // SAFETY: a plain call on a live reader.
    let sent = unsafe { reader.GetNativeMediaType(VIDEO, CURRENT) }.ok();
    let jpeg = sent.as_ref().and_then(|m| guid(m, MF_MT_SUBTYPE)) == Some(MFVideoFormat_MJPG);
    tracing::info!(
        target: "owncord_platform",
        ?size,
        jpeg,
        sent = ?sent.as_ref().and_then(range),
        given = ?given.as_ref().and_then(range),
        "camera picture"
    );
}
