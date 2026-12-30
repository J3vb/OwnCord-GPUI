//! Small pictures of what can be shared, for the user to pick from: one from
//! Windows Graphics Capture for each, made smaller on the graphics card and
//! then read. After J3vb/OwnCord
//! `Client/src-tauri/src/windows_capture/win/thumbs.rs` (AGPL-3.0).

use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Foundation::Metadata::ApiInformation;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_CPU_ACCESS_READ,
    D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_RESOURCE_MISC_GENERATE_MIPS,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::UI::WindowsAndMessaging::IsIconic;
use windows::core::{Error, Result, h};

use super::capture::{Capture, Grab};
use super::gpu::Gpu;
use crate::com::{Com, pointer};
use crate::screen::rules::halvings;
use crate::screen::{Link, Method, Output, Preview, Request, ScreenProblem, Shape, Size, SourceId};

/// Captured at the same time: each holds a picture of the source's full size
/// on the graphics card.
const AT_ONCE: usize = 6;

/// How long a source has to give its picture. A window that is not drawn
/// gives none.
const PATIENCE: Duration = Duration::from_millis(400);

/// How often it looks whether the pictures are still wanted.
const LOOK_UP: Duration = Duration::from_millis(50);

struct Waiting {
    index: usize,
    capture: Capture,
    until: Instant,
}

pub(in crate::capture::screen) fn previews(
    sources: &[SourceId],
    at_least: Size,
    each: &mut dyn FnMut(usize, Preview) -> bool,
    wanted: &dyn Fn() -> bool,
) -> std::result::Result<(), ScreenProblem> {
    let link = Arc::new(Link::new());
    let mut go_on = true;
    let _com = Com::start();
    let gpu = Gpu::without_video(None).map_err(super::failed("preview device"))?;
    let mut next = sources.iter().copied().enumerate();
    let mut waiting: Vec<Waiting> = Vec::new();
    loop {
        while waiting.len() < AT_ONCE
            && let Some((index, source)) = next.next()
        {
            if minimised(source) {
                continue;
            }
            // One that does not start has no picture; the others may.
            if let Ok(capture) = Capture::start(&request(source), None, &gpu, &link, 1) {
                let until = Instant::now() + PATIENCE;
                waiting.push(Waiting {
                    index,
                    capture,
                    until,
                });
            }
        }
        let Some(first) = waiting.iter().map(|w| w.until).min() else {
            return Ok(());
        };
        let left = first.saturating_duration_since(Instant::now());
        link.bell.wait(left.min(LOOK_UP));
        go_on &= wanted();
        waiting.retain_mut(|w| {
            go_on
                && match w.capture.newest() {
                    Ok(Some(grab)) => {
                        match smaller(&gpu, &grab, at_least) {
                            Ok(preview) => go_on = each(w.index, preview),
                            Err(e) => {
                                super::failed("preview")(e);
                            }
                        }
                        false
                    }
                    Ok(None) => Instant::now() < w.until,
                    Err(_) => false,
                }
        });
        if !go_on {
            return Ok(());
        }
    }
}

/// Whether a yellow frame shows around a source while it is captured.
pub(in crate::capture::screen) fn previews_show() -> bool {
    let (class, property) = (
        h!("Windows.Graphics.Capture.GraphicsCaptureSession"),
        h!("IsBorderRequired"),
    );
    !ApiInformation::IsPropertyPresent(class, property).unwrap_or(false)
}

/// Such a window gives no pictures.
fn minimised(source: SourceId) -> bool {
    match source {
        SourceId::Screen { .. } | SourceId::Portal { .. } => false,
        // SAFETY: a plain question; a dead window gives false.
        SourceId::Window { window, .. } => unsafe { IsIconic(HWND(pointer(window))) }.as_bool(),
    }
}

fn request(source: SourceId) -> Request {
    Request {
        source,
        // The capture takes the source as it is.
        shape: Shape {
            max: Size {
                width: u32::MAX,
                height: u32::MAX,
            },
            fps: 60,
            bitrate: 0,
        },
        output: Output::Pictures,
        cursor: false,
        method: Method::Auto,
        priority: false,
    }
}

fn texture(gpu: &Gpu, about: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D> {
    let mut texture = None;
    // SAFETY: the pointers are valid for the call, which stores an owned
    // interface.
    unsafe {
        gpu.device
            .CreateTexture2D(about, None, Some(&raw mut texture))
    }?;
    texture.ok_or_else(Error::empty)
}

/// Halves the picture on the card for as long as it covers `at_least`, and
/// reads what is left.
fn smaller(gpu: &Gpu, grab: &Grab, at_least: Size) -> Result<Preview> {
    let (times, size) = halvings(grab.content, at_least);
    let about = D3D11_TEXTURE2D_DESC {
        Width: grab.content.width,
        Height: grab.content.height,
        MipLevels: times + 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE)
            .0
            .cast_unsigned(),
        MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0.cast_unsigned(),
        ..D3D11_TEXTURE2D_DESC::default()
    };
    let steps = texture(gpu, &about)?;
    let read = texture(
        gpu,
        &D3D11_TEXTURE2D_DESC {
            Width: size.width,
            Height: size.height,
            MipLevels: 1,
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0.cast_unsigned(),
            MiscFlags: 0,
            ..about
        },
    )?;
    let part = D3D11_BOX {
        left: 0,
        top: 0,
        front: 0,
        right: grab.content.width,
        bottom: grab.content.height,
        back: 1,
    };
    // SAFETY: two textures of one device and format; the part lies in both,
    // and is valid for the call.
    unsafe {
        gpu.context.CopySubresourceRegion(
            &steps,
            0,
            0,
            0,
            0,
            &grab.texture,
            0,
            Some(&raw const part),
        );
    }
    if times > 0 {
        let mut view = None;
        // SAFETY: a texture made to be read by the card; the pointer is valid
        // for the call, which stores an owned interface.
        unsafe {
            gpu.device
                .CreateShaderResourceView(&steps, None, Some(&raw mut view))
        }?;
        let view = view.ok_or_else(Error::empty)?;
        // SAFETY: a view of all steps of a texture made for this.
        unsafe { gpu.context.GenerateMips(&view) };
    }
    // SAFETY: the last step has the size of `read`, in the same format.
    unsafe {
        gpu.context
            .CopySubresourceRegion(&read, 0, 0, 0, 0, &steps, times, None);
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: a texture made to be read; `mapped` is valid for the call, which
    // waits for the card.
    unsafe {
        gpu.context
            .Map(&read, 0, D3D11_MAP_READ, 0, Some(&raw mut mapped))
    }?;
    let (stride, row) = (mapped.RowPitch as usize, size.width as usize * 4);
    let mut bgra = Vec::with_capacity(row * size.height as usize);
    if !mapped.pData.is_null() && (1..=stride).contains(&row) && size.height > 0 {
        let length = stride * (size.height as usize - 1) + row;
        // SAFETY: the mapped texture holds that many rows, `stride` apart, and
        // stays mapped while the slice lives.
        let bytes = unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), length) };
        for line in bytes.chunks(stride) {
            bgra.extend_from_slice(line.get(..row).unwrap_or(line));
        }
        // The capture says nothing useful about how solid a pixel is.
        bgra.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    }
    // SAFETY: matches the successful `Map` above; the slice is gone.
    unsafe { gpu.context.Unmap(&read, 0) };
    Ok(Preview { size, bgra })
}
