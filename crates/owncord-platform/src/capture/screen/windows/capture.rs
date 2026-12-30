//! Pictures of a screen or a window through Windows Graphics Capture.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::core::{IInspectable, Interface};

use super::gpu::{Gpu, size_of_texture};
use super::{failed, item, noted};
use crate::screen::{Link, Request, ScreenProblem, Size};

/// A captured picture. Its texture does not change while this lives.
pub(super) struct Grab {
    pub(super) texture: ID3D11Texture2D,
    /// The part of the texture that holds the picture.
    pub(super) content: Size,
    /// When the screen showed it.
    pub(super) at: Instant,
    pub(super) hold: Hold,
    /// Pictures the system gave since the last one, with this one.
    pub(super) count: u64,
}

/// What keeps the texture of a [`Grab`].
pub(super) enum Hold {
    /// Windows' own, given back when dropped.
    Frame(Direct3D11CaptureFrame),
    /// A copy, used again when nobody holds it.
    Copy(#[expect(dead_code, reason = "only held")] Arc<()>),
}

impl Drop for Grab {
    fn drop(&mut self) {
        if let Hold::Frame(frame) = &self.hold {
            let _ = frame.Close();
        }
    }
}

/// Turns Windows' performance counter into [`Instant`]s.
#[derive(Debug, Clone, Copy)]
pub(super) struct Clock {
    /// Ticks a second.
    rate: i64,
}

impl Clock {
    pub(super) fn new() -> Self {
        let mut rate = 0;
        // SAFETY: `rate` is valid for the call.
        let _ = unsafe { QueryPerformanceFrequency(&raw mut rate) };
        Self { rate: rate.max(1) }
    }

    /// The moment the counter showed `ticks`; a later one than now is now.
    pub(super) fn at(self, ticks: i64) -> Instant {
        let mut now = 0;
        // SAFETY: `now` is valid for the call.
        let _ = unsafe { QueryPerformanceCounter(&raw mut now) };
        let ago = i128::from(now.saturating_sub(ticks).max(0)) * 1_000_000_000;
        let ago = u64::try_from(ago / i128::from(self.rate)).unwrap_or(0);
        let now = Instant::now();
        now.checked_sub(Duration::from_nanos(ago)).unwrap_or(now)
    }

    /// As [`Self::at`], for a time in steps of 100 ns.
    fn at_time(self, time: TimeSpan) -> Instant {
        let ticks = i128::from(time.Duration) * i128::from(self.rate) / 10_000_000;
        self.at(i64::try_from(ticks).unwrap_or(0))
    }
}

/// Pictures Windows makes ahead for a share: the one held as the newest, and
/// two in turn.
pub(super) const BUFFERS: i32 = 3;
const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

/// A running capture.
pub(super) struct Capture {
    device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    buffers: i32,
    closed: Arc<AtomicBool>,
    clock: Clock,
    /// Kept for its closed event.
    _item: GraphicsCaptureItem,
}

fn size_of_item(size: SizeInt32) -> Size {
    Size {
        width: u32::try_from(size.Width).unwrap_or(0),
        height: u32::try_from(size.Height).unwrap_or(0),
    }
}

impl Capture {
    pub(super) fn start(
        request: &Request,
        picked: Option<&GraphicsCaptureItem>,
        gpu: &Gpu,
        link: &Arc<Link>,
        buffers: i32,
    ) -> Result<Self, ScreenProblem> {
        let unsupported = noted("capture support", ScreenProblem::Unsupported);
        if !GraphicsCaptureSession::IsSupported().map_err(unsupported)? {
            return Err(ScreenProblem::Unsupported);
        }
        let item = match picked {
            Some(picked) => picked.clone(),
            None => item(request.source)?,
        };
        let size = item.Size().map_err(noted("size", ScreenProblem::Gone))?;
        let device = gpu.winrt().map_err(failed("capture device"))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, FORMAT, buffers, size)
            .map_err(failed("frame pool"))?;
        let closed = Arc::new(AtomicBool::new(false));
        let ring = Arc::clone(link);
        pool.FrameArrived(
            &TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
                ring.bell.ring();
                Ok(())
            }),
        )
        .map_err(failed("frame event"))?;
        let (ring, over) = (Arc::clone(link), Arc::clone(&closed));
        item.Closed(
            &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                over.store(true, Ordering::Release);
                ring.bell.ring();
                Ok(())
            }),
        )
        .map_err(failed("closed event"))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(failed("capture session"))?;
        // Windows 11; before it a yellow frame stays around the source.
        let _ = session.SetIsBorderRequired(false);
        let capture = Self {
            device,
            pool,
            session,
            size,
            buffers,
            closed,
            clock: Clock::new(),
            _item: item,
        };
        capture.set_fps(request.shape.fps);
        capture.set_cursor(request.cursor);
        capture
            .session
            .StartCapture()
            .map_err(failed("capture start"))?;
        Ok(capture)
    }

    /// Windows 11 24H2 makes no more pictures than are used; before it the
    /// extra ones are left out here.
    pub(super) fn set_fps(&self, fps: u32) {
        let interval = 10_000_000 / i64::from(fps.clamp(1, 240));
        let _ = self.session.SetMinUpdateInterval(TimeSpan {
            // Half of it. A screen's own steps rarely fit the interval: with
            // nearly all of it, one of 75 a second would give 37.
            Duration: interval / 2,
        });
    }

    /// Shows the pointer from the next picture on, or no more.
    pub(super) fn set_cursor(&self, on: bool) {
        let _ = self.session.SetIsCursorCaptureEnabled(on);
    }

    /// The size of the source.
    pub(super) fn size(&self) -> Size {
        size_of_item(self.size)
    }

    /// The newest picture since the last call.
    pub(super) fn newest(&mut self) -> Result<Option<Grab>, ScreenProblem> {
        if self.closed.load(Ordering::Acquire) {
            return Err(ScreenProblem::Gone);
        }
        let (mut newest, mut count) = (None, 0);
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            // Those in between are given back as the next one takes over.
            newest = Some(self.grab(frame)?);
            count += 1;
        }
        let Some(mut grab) = newest else {
            return Ok(None);
        };
        grab.count = count;
        let Hold::Frame(frame) = &grab.hold else {
            return Ok(Some(grab));
        };
        let content = frame.ContentSize().map_err(failed("frame size"))?;
        if content != self.size && content.Width > 0 && content.Height > 0 {
            // The next pictures come in the new size.
            self.pool
                .Recreate(&self.device, FORMAT, self.buffers, content)
                .map_err(failed("new frame pool"))?;
            self.size = content;
        }
        // Nothing to show of a window that was made as small as that.
        Ok(Some(grab).filter(|g| g.content.width > 1 && g.content.height > 1))
    }

    fn grab(&self, frame: Direct3D11CaptureFrame) -> Result<Grab, ScreenProblem> {
        let read = || {
            let content = frame.ContentSize()?;
            let at = self.clock.at_time(frame.SystemRelativeTime()?);
            let surface: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
            // SAFETY: a plain question to a live surface of our own device.
            let texture: ID3D11Texture2D = unsafe { surface.GetInterface() }?;
            Ok((content, at, texture))
        };
        match read() {
            Ok((content, at, texture)) => {
                let (content, whole) = (size_of_item(content), size_of_texture(&texture));
                Ok(Grab {
                    content: Size {
                        width: content.width.min(whole.width),
                        height: content.height.min(whole.height),
                    },
                    texture,
                    at,
                    hold: Hold::Frame(frame),
                    count: 1,
                })
            }
            Err(e) => {
                let _ = frame.Close();
                Err(failed("frame")(e))
            }
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
