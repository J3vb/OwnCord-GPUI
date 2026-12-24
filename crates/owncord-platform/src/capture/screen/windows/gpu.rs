//! The graphics card's part: a device on the card the source is shown by, and
//! the pass that scales a captured picture and turns it into the colours
//! video has (NV12, limited range).

use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::rc::Rc;

use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Win32::Foundation::{HMODULE, LUID, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_FLAG, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIDEO_COLOR, D3D11_VIDEO_COLOR_0,
    D3D11_VIDEO_COLOR_YCbCrA, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
    D3D11_VIDEO_PROCESSOR_COLOR_SPACE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
    D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_STREAM,
    D3D11_VIDEO_USAGE_PLAYBACK_NORMAL, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2D, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
    ID3D11Multithread, ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoDevice,
    ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView,
    ID3D11VideoProcessorOutputView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIDevice, IDXGIFactory1, IDXGIOutput,
};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::core::{Error, Interface, Result};

use crate::screen::rules::placed;
use crate::screen::{Output, Size};

/// The most a program without higher rights gets.
const HIGH_PRIORITY: i32 = 7;

/// A device on one graphics card.
pub(super) struct Gpu {
    pub(super) device: ID3D11Device,
    pub(super) context: ID3D11DeviceContext,
    /// The screen it is on, for Desktop Duplication.
    pub(super) output: Option<IDXGIOutput>,
    pub(super) name: String,
    pub(super) vendor: u32,
    /// Windows' number for the card.
    pub(super) luid: LUID,
    /// The card was asked for a higher priority and did not refuse.
    pub(super) priority: bool,
}

/// The card that shows `monitor`, and the monitor as it knows it. On another
/// one every picture would have to be copied between the cards.
fn card_of(monitor: Option<HMONITOR>) -> Option<(IDXGIAdapter, IDXGIOutput)> {
    let monitor = monitor?;
    // SAFETY: a plain COM constructor; the factory is owned here.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    for card in 0.. {
        // SAFETY: a call on a live factory; it fails past the last card.
        let adapter = unsafe { factory.EnumAdapters(card) }.ok()?;
        for n in 0.. {
            // SAFETY: a call on a live card; it fails past the last output.
            let Ok(output) = (unsafe { adapter.EnumOutputs(n) }) else {
                break;
            };
            // SAFETY: only writes the description it returns.
            let about = unsafe { output.GetDesc() };
            if about.is_ok_and(|about| about.Monitor == monitor) {
                return Some((adapter, output));
            }
        }
    }
    None
}

impl Gpu {
    /// A device on the card that shows `monitor`, else on Windows' first.
    pub(super) fn new(monitor: Option<HMONITOR>, priority: bool) -> Result<Self> {
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        Self::with(monitor, priority, flags)
    }

    /// One that only captures: Windows' stand-in for a card makes no video.
    pub(super) fn without_video(monitor: Option<HMONITOR>) -> Result<Self> {
        Self::with(monitor, false, D3D11_CREATE_DEVICE_BGRA_SUPPORT)
    }

    fn with(
        monitor: Option<HMONITOR>,
        priority: bool,
        flags: D3D11_CREATE_DEVICE_FLAG,
    ) -> Result<Self> {
        let (adapter, output) = card_of(monitor).unzip();
        let kind = if adapter.is_some() {
            D3D_DRIVER_TYPE_UNKNOWN
        } else {
            D3D_DRIVER_TYPE_HARDWARE
        };
        let (mut device, mut context) = (None, None);
        // SAFETY: the pointers are valid for the call, which stores owned
        // interfaces; the card, when there is one, is live.
        unsafe {
            D3D11CreateDevice(
                adapter.as_ref(),
                kind,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&raw mut device),
                None,
                Some(&raw mut context),
            )
        }?;
        let device: ID3D11Device = device.ok_or_else(Error::empty)?;
        let context: ID3D11DeviceContext = context.ok_or_else(Error::empty)?;
        // The capture and the encoder use the device on threads of their own.
        let threads: ID3D11Multithread = context.cast()?;
        // SAFETY: a plain call on a live device.
        let _ = unsafe { threads.SetMultithreadProtected(true) };
        let dxgi: IDXGIDevice = device.cast()?;
        // SAFETY: a plain call on a live device; one that refuses goes on at
        // the usual priority.
        let raised = priority && unsafe { dxgi.SetGPUThreadPriority(HIGH_PRIORITY) }.is_ok();
        // SAFETY: a plain call on a live device.
        let adapter = unsafe { dxgi.GetAdapter() }?;
        // SAFETY: only writes the description it returns.
        let about = unsafe { adapter.GetDesc() }?;
        let text = &about.Description;
        let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
        Ok(Self {
            device,
            context,
            output,
            name: String::from_utf16_lossy(text.get(..end).unwrap_or(text)),
            vendor: about.VendorId,
            luid: about.AdapterLuid,
            priority: raised,
        })
    }

    /// The device as Windows' capture takes it.
    pub(super) fn winrt(&self) -> Result<IDirect3DDevice> {
        let dxgi: IDXGIDevice = self.device.cast()?;
        // SAFETY: a plain call on a live device.
        unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }?.cast()
    }

    /// Whether the card was taken away or its driver restarted.
    pub(super) fn check(&self) -> Result<()> {
        // SAFETY: a plain question to a live device.
        unsafe { self.device.GetDeviceRemovedReason() }
    }

    /// A texture the card can draw into.
    pub(super) fn texture(&self, size: Size, format: DXGI_FORMAT) -> Result<ID3D11Texture2D> {
        let about = D3D11_TEXTURE2D_DESC {
            Width: size.width,
            Height: size.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE)
                .0
                .cast_unsigned(),
            ..D3D11_TEXTURE2D_DESC::default()
        };
        let mut texture = None;
        // SAFETY: the pointers are valid for the call, which stores an owned
        // interface.
        unsafe {
            self.device
                .CreateTexture2D(&raw const about, None, Some(&raw mut texture))
        }?;
        texture.ok_or_else(Error::empty)
    }
}

/// The size of a texture.
pub(super) fn size_of_texture(texture: &ID3D11Texture2D) -> Size {
    let mut about = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: `about` is valid for the call, which fills it.
    unsafe { texture.GetDesc(&raw mut about) };
    Size {
        width: about.Width,
        height: about.Height,
    }
}

/// A scaled picture. The encoder keeps it for as long as it reads it.
pub(super) struct Picture {
    pub(super) texture: ID3D11Texture2D,
    view: ID3D11VideoProcessorOutputView,
}

/// The most pictures one scaler makes: what the encoder can hold, the newest
/// and the next.
const PICTURES: usize = super::encoder::UNDER_WAY + 2;

/// Full range for the screen's own colours, as the bits of
/// `D3D11_VIDEO_PROCESSOR_COLOR_SPACE`.
const SCREEN_COLOURS: u32 = 0;

/// The colours a scaler gives, both in limited range: BT.709 beside the
/// encoder, which says so in its stream, and BT.601 for pictures, which the
/// call's own encoders expect and VP8 cannot say otherwise.
fn video_colours(output: Output) -> u32 {
    let bt709 = u32::from(output == Output::Video);
    (bt709 << 2) | (1 << 4)
}

/// Scales pictures of one size into another. A new size needs a new one.
pub(super) struct Scaler {
    video: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    kinds: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    from: Size,
    pub(super) to: Size,
    /// A capture gives the same few textures in turn.
    views: HashMap<usize, ID3D11VideoProcessorInputView>,
    pictures: Vec<Rc<Picture>>,
}

impl Scaler {
    pub(super) fn new(gpu: &Gpu, from: Size, to: Size, fps: u32, given: Output) -> Result<Self> {
        let video: ID3D11VideoDevice = gpu.device.cast()?;
        let context: ID3D11VideoContext = gpu.context.cast()?;
        let rate = DXGI_RATIONAL {
            Numerator: fps.max(1),
            Denominator: 1,
        };
        let about = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: from.width,
            InputHeight: from.height,
            OutputFrameRate: rate,
            OutputWidth: to.width,
            OutputHeight: to.height,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        // SAFETY: the description is valid for the call.
        let kinds = unsafe { video.CreateVideoProcessorEnumerator(&raw const about) }?;
        // SAFETY: a plain question to a live interface.
        let support = unsafe { kinds.CheckVideoProcessorFormat(DXGI_FORMAT_NV12) }?;
        if support
            & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT
                .0
                .cast_unsigned()
            == 0
        {
            return Err(Error::empty());
        }
        // SAFETY: a plain call on live interfaces of one device.
        let processor = unsafe { video.CreateVideoProcessor(&kinds, 0) }?;
        let colours = |bits| D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: bits };
        let (screen, output) = (colours(SCREEN_COLOURS), colours(video_colours(given)));
        // SAFETY: the colour space is valid for the call.
        unsafe { context.VideoProcessorSetOutputColorSpace(&processor, &raw const output) };
        // SAFETY: as above.
        unsafe { context.VideoProcessorSetStreamColorSpace(&processor, 0, &raw const screen) };
        // SAFETY: a plain call on live interfaces of one device.
        unsafe {
            context.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
        }
        // No sharpening or denoising of a screen.
        // SAFETY: as above.
        unsafe { context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false) };
        let black = D3D11_VIDEO_COLOR {
            Anonymous: D3D11_VIDEO_COLOR_0 {
                YCbCr: D3D11_VIDEO_COLOR_YCbCrA {
                    Y: 16.0 / 255.0,
                    Cb: 0.5,
                    Cr: 0.5,
                    A: 1.0,
                },
            },
        };
        // SAFETY: the colour is valid for the call, and in the form it says.
        unsafe {
            context.VideoProcessorSetOutputBackgroundColor(&processor, true, &raw const black);
        }
        Ok(Self {
            video,
            context,
            kinds,
            processor,
            from,
            to,
            views: HashMap::new(),
            pictures: Vec::new(),
        })
    }

    /// Whether it scales pictures of `from` into `to`.
    pub(super) fn fits(&self, from: Size, to: Size) -> bool {
        (self.from, self.to) == (from, to)
    }

    fn view(&mut self, input: &ID3D11Texture2D) -> Result<ID3D11VideoProcessorInputView> {
        let key = input.as_raw().addr();
        if let Some(view) = self.views.get(&key) {
            return Ok(view.clone());
        }
        let about = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            ..D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC::default()
        };
        let mut view = None;
        // SAFETY: a texture of the same device, and pointers valid for the
        // call, which stores an owned interface.
        unsafe {
            self.video.CreateVideoProcessorInputView(
                input,
                &self.kinds,
                &raw const about,
                Some(&raw mut view),
            )
        }?;
        let view: ID3D11VideoProcessorInputView = view.ok_or_else(Error::empty)?;
        // A capture that was set up again brings new textures. A view keeps
        // its texture, so no other one can get a key in use.
        if self.views.len() >= 8 {
            self.views.clear();
        }
        self.views.insert(key, view.clone());
        Ok(view)
    }

    /// A picture nobody reads any more, or a new one; `None` when there are
    /// enough of them.
    fn free(&mut self, gpu: &Gpu) -> Result<Option<Rc<Picture>>> {
        if let Some(free) = self.pictures.iter().find(|p| Rc::strong_count(p) == 1) {
            return Ok(Some(Rc::clone(free)));
        }
        if self.pictures.len() >= PICTURES {
            return Ok(None);
        }
        let texture = gpu.texture(self.to, DXGI_FORMAT_NV12)?;
        let about = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC::default()
        };
        let mut view = None;
        // SAFETY: a texture of the same device, and pointers valid for the
        // call, which stores an owned interface.
        unsafe {
            self.video.CreateVideoProcessorOutputView(
                &texture,
                &self.kinds,
                &raw const about,
                Some(&raw mut view),
            )
        }?;
        let view = view.ok_or_else(Error::empty)?;
        let picture = Rc::new(Picture { texture, view });
        self.pictures.push(Rc::clone(&picture));
        Ok(Some(picture))
    }

    /// Scales the `content` part of `input`. `None` when every picture is
    /// still being read.
    pub(super) fn scale(
        &mut self,
        gpu: &Gpu,
        input: &ID3D11Texture2D,
        content: Size,
    ) -> Result<Option<Rc<Picture>>> {
        let Some(picture) = self.free(gpu)? else {
            return Ok(None);
        };
        let view = self.view(input)?;
        let side = |v: u32| i32::try_from(v).unwrap_or(i32::MAX);
        let source = RECT {
            left: 0,
            top: 0,
            right: side(content.width.min(self.from.width)),
            bottom: side(content.height.min(self.from.height)),
        };
        let [left, top, right, bottom] = placed(content, self.to);
        let target = RECT {
            left,
            top,
            right,
            bottom,
        };
        // SAFETY: the rectangle is valid for the call.
        unsafe {
            self.context.VideoProcessorSetStreamSourceRect(
                &self.processor,
                0,
                true,
                Some(&raw const source),
            );
        }
        // SAFETY: as above.
        unsafe {
            self.context.VideoProcessorSetStreamDestRect(
                &self.processor,
                0,
                true,
                Some(&raw const target),
            );
        }
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(view)),
            ..D3D11_VIDEO_PROCESSOR_STREAM::default()
        };
        // SAFETY: views and processor belong to one device, and the stream
        // lives through the call.
        let scaled = unsafe {
            self.context.VideoProcessorBlt(
                &self.processor,
                &picture.view,
                0,
                std::slice::from_ref(&stream),
            )
        };
        // SAFETY: set above and dropped only here; `stream` is not used again.
        unsafe { ManuallyDrop::drop(&mut stream.pInputSurface) };
        scaled?;
        // Starts the work without waiting for it.
        // SAFETY: a plain call on a live context.
        unsafe { gpu.context.Flush() };
        Ok(Some(picture))
    }
}
