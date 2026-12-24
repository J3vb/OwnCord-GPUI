//! Which encoders the graphics cards have, and the device they work with.

use windows::Win32::Foundation::E_NOTIMPL;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFDXGIDeviceManager, IMFTransform, MFMediaType_Video, MFT_CATEGORY_VIDEO_ENCODER,
    MFT_ENUM_ADAPTER_LUID, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_MESSAGE_SET_D3D_MANAGER, MFT_REGISTER_TYPE_INFO, MFVideoFormat_H264,
};
use windows::core::{Error, Interface, Result};

use super::super::gpu::Gpu;
use crate::media_foundation::{Functions, taken};

/// `VEN_10DE` as the number the card gives.
pub(in crate::capture::screen::windows) fn vendor_id(text: &str) -> Option<u32> {
    let digits = text.trim().to_ascii_uppercase();
    u32::from_str_radix(digits.strip_prefix("VEN_")?, 16).ok()
}

/// The H.264 encoders of graphics cards, the best first, and whether each is
/// surely of the card of `gpu`.
pub(super) fn hardware(gpu: &Gpu) -> Result<Vec<(IMFActivate, bool)>> {
    let own = own_hardware(gpu).unwrap_or_else(|error| {
        tracing::info!(target: "owncord_platform", %error, "no encoders by graphics card");
        Vec::new()
    });
    let sure = !own.is_empty();
    let found = if sure { own } else { any_hardware()? };
    Ok(found.into_iter().map(|e| (e, sure)).collect())
}

static WANTED: MFT_REGISTER_TYPE_INFO = MFT_REGISTER_TYPE_INFO {
    guidMajorType: MFMediaType_Video,
    guidSubtype: MFVideoFormat_H264,
};

fn best_first() -> u32 {
    (MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER)
        .0
        .cast_unsigned()
}

/// The encoders of this card.
fn own_hardware(gpu: &Gpu) -> Result<Vec<IMFActivate>> {
    let functions = Functions::get().ok_or_else(Error::empty)?;
    let enumerate = functions.enum_transforms_of.ok_or(E_NOTIMPL)?;
    let mut card = None;
    // SAFETY: `card` is valid for the call, which stores an owned interface.
    unsafe { (functions.create_attributes)(&raw mut card, 1) }.ok()?;
    let card = card.ok_or_else(Error::empty)?;
    // The structure as it lies in memory.
    let [a, b, c, d] = gpu.luid.LowPart.to_ne_bytes();
    let [e, f, g, h] = gpu.luid.HighPart.to_ne_bytes();
    // SAFETY: the id and the bytes live through the call.
    unsafe { card.SetBlob(&MFT_ENUM_ADAPTER_LUID, &[a, b, c, d, e, f, g, h]) }?;
    let mut found = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: the pointers are valid for the call, which stores an array of
    // `count` owned interfaces that the caller frees.
    unsafe {
        enumerate(
            MFT_CATEGORY_VIDEO_ENCODER,
            best_first(),
            std::ptr::null(),
            &raw const WANTED,
            card.as_raw(),
            &raw mut found,
            &raw mut count,
        )
    }
    .ok()?;
    // SAFETY: made by the successful call above, for the caller to free.
    Ok(unsafe { taken(found, count) })
}

/// The encoders Windows names without a card.
fn any_hardware() -> Result<Vec<IMFActivate>> {
    let functions = Functions::get().ok_or_else(Error::empty)?;
    let mut found = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: the pointers are valid for the call, which stores an array of
    // `count` owned interfaces that the caller frees.
    unsafe {
        (functions.enum_transforms)(
            MFT_CATEGORY_VIDEO_ENCODER,
            best_first(),
            std::ptr::null(),
            &raw const WANTED,
            &raw mut found,
            &raw mut count,
        )
    }
    .ok()?;
    // SAFETY: made by the successful call above, for the caller to free.
    Ok(unsafe { taken(found, count) })
}

/// Lets the encoder work with the device the pictures are on.
pub(super) fn share_device(gpu: &Gpu, transform: &IMFTransform) -> Result<IMFDXGIDeviceManager> {
    let functions = Functions::get().ok_or_else(Error::empty)?;
    let (mut token, mut made) = (0, None);
    // SAFETY: both pointers are valid for the call, which stores an owned
    // interface.
    unsafe { (functions.create_device_manager)(&raw mut token, &raw mut made) }.ok()?;
    let manager: IMFDXGIDeviceManager = made.ok_or_else(Error::empty)?;
    // SAFETY: a live device, and the token that came with the manager.
    unsafe { manager.ResetDevice(&gpu.device, token) }?;
    let value = manager.as_raw().expose_provenance();
    // SAFETY: this message takes a live device manager, of which the encoder
    // keeps its own reference.
    unsafe { transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, value) }?;
    Ok(manager)
}
