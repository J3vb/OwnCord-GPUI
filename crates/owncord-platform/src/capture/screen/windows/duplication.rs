//! Pictures of a whole screen through Desktop Duplication, for when Windows
//! Graphics Capture does not start. It says nothing when a picture is there,
//! so a thread of its own waits for them and copies each one on the card.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::DXGI_MODE_ROTATION_IDENTITY;
use windows::Win32::Graphics::Dxgi::Common::DXGI_MODE_ROTATION_UNSPECIFIED;
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_SESSION_DISCONNECTED, DXGI_ERROR_UNSUPPORTED,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIOutput1, IDXGIOutputDuplication,
};
use windows::core::{Error, Interface};

use super::capture::{Clock, Grab, Hold};
use super::gpu::{Gpu, size_of_texture};
use super::{failed, noted};
use crate::screen::rules::Refused;
use crate::screen::{Link, ScreenProblem, Size, lock};

/// How long the thread sleeps between two looks for a picture. It does not wait
/// inside `AcquireNextFrame`: that keeps the device to itself meanwhile, and the
/// scaling and the encoder stand still until the screen changes (G-693).
const LOOK: Duration = Duration::from_millis(2);

/// What the thread shares with the capture.
struct Shared {
    newest: Mutex<Option<Result<Grab, ScreenProblem>>>,
    stop: AtomicBool,
    link: Arc<Link>,
}

/// A running capture of a screen.
pub(super) struct Duplication {
    shared: Arc<Shared>,
    size: Size,
}

/// The thread's copies: used again when nobody holds one.
struct Copies(Vec<(ID3D11Texture2D, Arc<()>)>);

/// The newest, the one before it, the one being made and one to spare.
const COPIES: usize = 4;

impl Copies {
    fn free(
        &mut self,
        gpu: &Gpu,
        like: &ID3D11Texture2D,
    ) -> windows::core::Result<Option<(ID3D11Texture2D, Arc<()>)>> {
        let size = size_of_texture(like);
        self.0
            .retain(|(texture, _)| size_of_texture(texture) == size);
        if let Some((texture, hold)) = self.0.iter().find(|(_, h)| Arc::strong_count(h) == 1) {
            return Ok(Some((texture.clone(), Arc::clone(hold))));
        }
        if self.0.len() >= COPIES {
            return Ok(None);
        }
        let format = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
        let copy = (gpu.texture(size, format)?, Arc::new(()));
        self.0.push(copy.clone());
        Ok(Some(copy))
    }
}

/// The parts of a [`Gpu`] that go to the thread.
struct Taken {
    output: IDXGIOutput1,
    /// `None` while Windows keeps the screen to itself.
    duplication: Option<IDXGIOutputDuplication>,
}

/// The pictures of the screen. A turned screen is refused: its pictures come
/// lying down.
fn duplicate(
    output: &IDXGIOutput1,
    device: &ID3D11Device,
) -> windows::core::Result<IDXGIOutputDuplication> {
    // SAFETY: a plain call on live interfaces of one card.
    let duplication = unsafe { output.DuplicateOutput(device) }?;
    // SAFETY: only writes the description it returns.
    let turned = unsafe { duplication.GetDesc() }.Rotation;
    if [DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED].contains(&turned) {
        Ok(duplication)
    } else {
        Err(DXGI_ERROR_UNSUPPORTED.into())
    }
}

impl Duplication {
    pub(super) fn start(gpu: &Arc<Gpu>, link: &Arc<Link>) -> Result<Self, ScreenProblem> {
        let unsupported = |step| noted(step, ScreenProblem::Unsupported);
        let output = gpu.output.as_ref().ok_or(ScreenProblem::Unsupported)?;
        let output: IDXGIOutput1 = output.cast().map_err(unsupported("screen"))?;
        // Other refusals pass: a lock screen, or the share before this one
        // that still lets go.
        let duplication = duplicate(&output, &gpu.device).map_err(|e| {
            let problem = if e.code() == DXGI_ERROR_UNSUPPORTED {
                ScreenProblem::Unsupported
            } else {
                ScreenProblem::Failed
            };
            noted("desktop duplication", problem)(e)
        })?;
        // SAFETY: only writes the description it returns.
        let about = unsafe { duplication.GetDesc() };
        let shared = Arc::new(Shared {
            newest: Mutex::new(None),
            stop: AtomicBool::new(false),
            link: Arc::clone(link),
        });
        let taken = Taken {
            output,
            duplication: Some(duplication),
        };
        let (gpu, its) = (Arc::clone(gpu), Arc::clone(&shared));
        std::thread::Builder::new()
            .name("oc-screen-dup".into())
            .spawn(move || watch(&gpu, taken, &its))
            .map_err(|_| ScreenProblem::Failed)?;
        Ok(Self {
            shared,
            size: Size {
                width: about.ModeDesc.Width,
                height: about.ModeDesc.Height,
            },
        })
    }

    pub(super) fn size(&self) -> Size {
        self.size
    }

    pub(super) fn newest(&mut self) -> Result<Option<Grab>, ScreenProblem> {
        let grab = lock(&self.shared.newest).take().transpose()?;
        if let Some(grab) = &grab {
            self.size = grab.content;
        }
        Ok(grab)
    }
}

impl Drop for Duplication {
    fn drop(&mut self) {
        // The thread is not waited for: it ends within one look.
        self.shared.stop.store(true, Ordering::Release);
    }
}

fn watch(gpu: &Gpu, mut taken: Taken, shared: &Shared) {
    let clock = Clock::new();
    let mut copies = Copies(Vec::new());
    while !shared.stop.load(Ordering::Acquire) {
        let Some(duplication) = &taken.duplication else {
            match back(gpu, &taken.output, shared) {
                Ok(Some(duplication)) => taken.duplication = Some(duplication),
                Ok(None) => return,
                Err(e) => {
                    *lock(&shared.newest) = Some(Err(failed("desktop duplication")(e)));
                    shared.link.bell.ring();
                    return;
                }
            }
            continue;
        };
        let next = next(gpu, duplication, &mut copies, clock);
        if let Err(e) = &next
            && e.code() == DXGI_ERROR_ACCESS_LOST
        {
            tracing::info!(target: "owncord_platform", "the screen was taken away");
            // Windows gives the screen again only once the old one is let go.
            taken.duplication = None;
            continue;
        }
        let next = match next {
            Ok(None) => {
                rest();
                continue;
            }
            Ok(Some(grab)) => Ok(grab),
            Err(e) => Err(failed("desktop duplication")(e)),
        };
        let over = next.is_err();
        {
            let mut newest = lock(&shared.newest);
            let missed = match &*newest {
                Some(Ok(old)) => old.count,
                _ => 0,
            };
            *newest = Some(next.map(|mut grab| {
                grab.count += missed;
                grab
            }));
        }
        shared.link.bell.ring();
        if over {
            return;
        }
    }
}

/// Asks for the screen again until Windows gives it; `None` when the capture
/// ended meanwhile. The last picture stays until then.
fn back(
    gpu: &Gpu,
    output: &IDXGIOutput1,
    shared: &Shared,
) -> windows::core::Result<Option<IDXGIOutputDuplication>> {
    let mut refused = Refused::new(Instant::now());
    while !shared.stop.load(Ordering::Acquire) {
        let error = match duplicate(output, &gpu.device) {
            Ok(duplication) => return Ok(Some(duplication)),
            Err(error) => error,
        };
        let locked = [E_ACCESSDENIED, DXGI_ERROR_SESSION_DISCONNECTED].contains(&error.code());
        if !refused.again(locked, Instant::now()) {
            return Err(error);
        }
        let pause = if locked { 250 } else { 50 };
        std::thread::park_timeout(Duration::from_millis(pause));
    }
    Ok(None)
}

#[expect(
    clippy::disallowed_methods,
    reason = "a thread of its own, without tokio; `park_timeout` rounds up to 15 ms on Windows"
)]
fn rest() {
    std::thread::sleep(LOOK);
}

/// The next picture, when there is one.
fn next(
    gpu: &Gpu,
    duplication: &IDXGIOutputDuplication,
    copies: &mut Copies,
    clock: Clock,
) -> windows::core::Result<Option<Grab>> {
    let mut about = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut resource = None;
    // SAFETY: the pointers are valid for the call, which stores an owned
    // interface.
    let got = unsafe { duplication.AcquireNextFrame(0, &raw mut about, &raw mut resource) };
    match got {
        Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
        got => got?,
    }
    let copy = || {
        // Only the mouse moved.
        if about.LastPresentTime == 0 {
            return Ok(None);
        }
        let source: ID3D11Texture2D = resource.ok_or_else(Error::empty)?.cast()?;
        let Some((texture, hold)) = copies.free(gpu, &source)? else {
            return Ok(None);
        };
        // SAFETY: two textures of one device, of the same size and format.
        unsafe { gpu.context.CopyResource(&texture, &source) };
        // Starts the work without waiting for it.
        // SAFETY: a plain call on a live context.
        unsafe { gpu.context.Flush() };
        Ok(Some(Grab {
            content: size_of_texture(&texture),
            texture,
            at: clock.at(about.LastPresentTime),
            hold: Hold::Copy(hold),
            count: u64::from(about.AccumulatedFrames.max(1)),
        }))
    };
    let grab = copy();
    // SAFETY: matches the successful `AcquireNextFrame` above.
    unsafe { duplication.ReleaseFrame() }?;
    grab
}
