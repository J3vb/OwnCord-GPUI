//! The picture given to the encoder.

use std::rc::Rc;

use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::{IMF2DBuffer, IMFMediaBuffer};
use windows::core::{Error, Interface, Result};

use super::super::gpu::Picture;
use crate::media_foundation::Functions;
#[cfg(test)]
use crate::media_foundation::buffer;

/// What is encoded.
#[derive(Clone)]
pub(in crate::capture::screen::windows) enum Input {
    /// A picture on the card.
    Picture(Rc<Picture>),
    /// NV12 in memory, for the software encoder the tests use.
    #[cfg(test)]
    Memory(Rc<Vec<u8>>),
}

impl Input {
    pub(super) fn buffer(&self) -> Result<IMFMediaBuffer> {
        match self {
            Self::Picture(picture) => surface(&picture.texture),
            #[cfg(test)]
            Self::Memory(data) => buffer(data.len(), 0, data),
        }
    }
}

fn surface(texture: &ID3D11Texture2D) -> Result<IMFMediaBuffer> {
    let functions = Functions::get().ok_or_else(Error::empty)?;
    let mut made = None;
    // SAFETY: the id and the texture belong together, and `made` is valid for
    // the call, which stores an owned interface.
    unsafe {
        (functions.create_surface_buffer)(
            &ID3D11Texture2D::IID,
            texture.as_raw(),
            0,
            false.into(),
            &raw mut made,
        )
    }
    .ok()?;
    let buffer = made.ok_or_else(Error::empty)?;
    let plane: IMF2DBuffer = buffer.cast()?;
    // SAFETY: a plain question to a live buffer.
    let length = unsafe { plane.GetContiguousLength() }?;
    // SAFETY: the length the buffer itself gave.
    unsafe { buffer.SetCurrentLength(length) }?;
    Ok(buffer)
}
