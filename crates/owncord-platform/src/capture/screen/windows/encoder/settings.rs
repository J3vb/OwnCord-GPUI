//! How the encoder is set up: its streams, its media types and its settings.

use windows::Win32::Foundation::{E_NOTIMPL, S_OK};
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncCommonBufferSize, CODECAPI_AVEncCommonMeanBitRate,
    CODECAPI_AVEncCommonRateControlMode, CODECAPI_AVEncMPVDefaultBPictureCount,
    CODECAPI_AVEncMPVGOPSize, CODECAPI_AVLowLatencyMode, ICodecAPI, IMFMediaType, IMFTransform,
    MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE,
    MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE,
    MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX, MFMediaType_Video, MFNominalRange_16_235,
    MFVideoInterlace_Progressive, MFVideoPrimaries_BT709, MFVideoTransFunc_709,
    MFVideoTransferMatrix_BT709, eAVEncCommonRateControlMode_CBR,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, Result};

use super::{KEYFRAMES_APART, Want};
use crate::media_foundation::media_type;

pub(super) fn streams(transform: &IMFTransform) -> Result<(u32, u32)> {
    let (mut input, mut output) = ([0], [0]);
    // SAFETY: both arrays are valid for the call.
    match unsafe { transform.GetStreamIDs(&mut input, &mut output) } {
        // Its streams are simply numbered.
        Err(e) if e.code() == E_NOTIMPL => Ok((0, 0)),
        Err(e) if e.code() != S_OK => Err(e),
        _ => Ok((input[0], output[0])),
    }
}

/// Bytes the encoder may be ahead of its bit rate: a quarter of a second.
pub(super) fn room_for(bitrate: u32) -> u32 {
    bitrate / 8 / 4
}

/// Tells the encoder to give each picture at once and to keep to the bit
/// rate. An encoder may not know a setting; what comes out is H.264 anyway.
pub(super) fn settings(codec: &ICodecAPI, want: Want) {
    let mut told = vec![
        tell_flag(codec, &CODECAPI_AVLowLatencyMode),
        tell(
            codec,
            &CODECAPI_AVEncCommonRateControlMode,
            eAVEncCommonRateControlMode_CBR.0.cast_unsigned(),
        ),
    ];
    told.extend(
        [
            (&CODECAPI_AVEncCommonMeanBitRate, want.bitrate),
            (&CODECAPI_AVEncCommonBufferSize, room_for(want.bitrate)),
            (&CODECAPI_AVEncMPVGOPSize, KEYFRAMES_APART),
            (&CODECAPI_AVEncMPVDefaultBPictureCount, 0),
        ]
        .map(|(key, value)| tell(codec, key, value)),
    );
    let refused = told.iter().filter(|t| t.is_err()).count();
    tracing::info!(target: "owncord_platform", refused, "encoder settings told");
}

pub(super) fn tell(codec: &ICodecAPI, key: &GUID, value: u32) -> Result<()> {
    // SAFETY: the id and the value live through the call.
    unsafe { codec.SetValue(key, &VARIANT::from(value)) }
}

fn tell_flag(codec: &ICodecAPI, key: &GUID) -> Result<()> {
    // SAFETY: as in `tell`.
    unsafe { codec.SetValue(key, &VARIANT::from(true)) }
}

pub(super) fn set(media: &IMFMediaType, key: &GUID, value: u32) -> Result<()> {
    // SAFETY: the id lives through the call.
    unsafe { media.SetUINT32(key, value) }
}

/// What both sides of the encoder say about the pictures.
pub(super) fn kind(want: Want, subtype: GUID) -> Result<IMFMediaType> {
    let media = media_type()?;
    for (key, value) in [
        (&MF_MT_MAJOR_TYPE, &MFMediaType_Video),
        (&MF_MT_SUBTYPE, &subtype),
    ] {
        // SAFETY: both ids live through the call.
        unsafe { media.SetGUID(key, value) }?;
    }
    let both = |high: u32, low: u32| (u64::from(high) << 32) | u64::from(low);
    for (key, value) in [
        (&MF_MT_FRAME_SIZE, both(want.size.width, want.size.height)),
        (&MF_MT_FRAME_RATE, both(want.fps.max(1), 1)),
        (&MF_MT_PIXEL_ASPECT_RATIO, both(1, 1)),
    ] {
        // SAFETY: the id lives through the call.
        unsafe { media.SetUINT64(key, value) }?;
    }
    for (key, value) in [
        (&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0),
        (&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0),
        (&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0),
        (&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0),
        (&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0),
    ] {
        set(&media, key, value.cast_unsigned())?;
    }
    Ok(media)
}
