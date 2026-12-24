//! Brings pictures from the graphics card into normal memory, for a video
//! made there. The card copies while the thread goes on; the copy is read
//! once it is done.

use std::collections::VecDeque;
use std::time::Instant;

use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::core::{Error, Result};

use super::gpu::Gpu;
use crate::screen::{Picture, Pixels, Size};

/// Pictures copied at the same time.
const UNDER_WAY: usize = 2;

/// What a picture is, beside its pixels.
#[derive(Debug, Clone, Copy)]
pub(super) struct About {
    /// The size it is to be sent at.
    pub(super) size: Size,
    pub(super) at: Instant,
    pub(super) repeat: bool,
}

struct Copy {
    texture: ID3D11Texture2D,
    about: About,
}

/// Reads pictures of one size and form. Another one needs a new reader.
pub(super) struct Reader {
    size: Size,
    format: DXGI_FORMAT,
    free: Vec<ID3D11Texture2D>,
    under_way: VecDeque<Copy>,
}

impl Reader {
    /// One for pictures of `size`: scaled ones (NV12), or as the screen
    /// gives them.
    pub(super) fn new(size: Size, scaled: bool) -> Self {
        Self {
            size,
            format: if scaled {
                DXGI_FORMAT_NV12
            } else {
                DXGI_FORMAT_B8G8R8A8_UNORM
            },
            free: Vec::new(),
            under_way: VecDeque::new(),
        }
    }

    pub(super) fn fits(&self, size: Size, scaled: bool) -> bool {
        self.size == size && (self.format == DXGI_FORMAT_NV12) == scaled
    }

    /// Whether it takes another picture now.
    pub(super) fn room(&self) -> bool {
        self.under_way.len() < UNDER_WAY
    }

    /// Whether a copy is still to be read.
    pub(super) fn busy(&self) -> bool {
        !self.under_way.is_empty()
    }

    fn texture(&mut self, gpu: &Gpu) -> Result<ID3D11Texture2D> {
        if let Some(texture) = self.free.pop() {
            return Ok(texture);
        }
        let about = D3D11_TEXTURE2D_DESC {
            Width: self.size.width,
            Height: self.size.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: self.format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0.cast_unsigned(),
            ..D3D11_TEXTURE2D_DESC::default()
        };
        let mut texture = None;
        // SAFETY: the pointers are valid for the call, which stores an owned
        // interface.
        unsafe {
            gpu.device
                .CreateTexture2D(&raw const about, None, Some(&raw mut texture))
        }?;
        texture.ok_or_else(Error::empty)
    }

    /// Starts copying the top left part of `from` that has this reader's
    /// size.
    pub(super) fn give(&mut self, gpu: &Gpu, from: &ID3D11Texture2D, about: About) -> Result<()> {
        let texture = self.texture(gpu)?;
        let part = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: self.size.width,
            bottom: self.size.height,
            back: 1,
        };
        // SAFETY: two textures of one device and format; the part lies in
        // both, and is valid for the call.
        unsafe {
            gpu.context
                .CopySubresourceRegion(&texture, 0, 0, 0, 0, from, 0, Some(&raw const part));
        }
        // Starts the work without waiting for it.
        // SAFETY: a plain call on a live context.
        unsafe { gpu.context.Flush() };
        self.under_way.push_back(Copy { texture, about });
        Ok(())
    }

    /// Hands the copies that are done to `take`.
    pub(super) fn finished(&mut self, gpu: &Gpu, mut take: impl FnMut(Picture<'_>)) -> Result<()> {
        while let Some(copy) = self.under_way.front() {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: a texture made to be read, not mapped now; `mapped` is
            // valid for the call.
            let read = unsafe {
                gpu.context.Map(
                    &copy.texture,
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0.cast_unsigned(),
                    Some(&raw mut mapped),
                )
            };
            match read {
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => return Ok(()),
                read => read?,
            }
            let stride = mapped.RowPitch as usize;
            let (width, height) = (self.size.width as usize, self.size.height as usize);
            let scaled = self.format == DXGI_FORMAT_NV12;
            // NV12: the rows of the luma, then half as many of the colours.
            let (rows, row) = if scaled {
                (height + height / 2, width)
            } else {
                (height, width * 4)
            };
            let length = stride * rows.saturating_sub(1) + row;
            if !mapped.pData.is_null() && row <= stride && rows > 0 {
                // SAFETY: the mapped texture holds that many rows, `stride`
                // apart, and stays mapped while the slice lives.
                let bytes =
                    unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), length) };
                let pixels = if scaled {
                    let (y, uv) = bytes.split_at((stride * height).min(length));
                    Pixels::Nv12 { y, uv, stride }
                } else {
                    Pixels::Bgra {
                        bgra: bytes,
                        stride,
                        size: self.size,
                    }
                };
                let About { size, at, repeat } = copy.about;
                take(Picture {
                    pixels,
                    size,
                    at,
                    repeat,
                });
            }
            // SAFETY: matches the successful `Map` above; the slice is gone.
            unsafe { gpu.context.Unmap(&copy.texture, 0) };
            if let Some(copy) = self.under_way.pop_front() {
                self.free.push(copy.texture);
            }
        }
        Ok(())
    }
}
