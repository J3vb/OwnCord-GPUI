//! A camera of plain pictures, for tests here and in the interop peer.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use owncord_voice_api::DeviceInfo;

use super::system::lock;
use super::{CameraError, CameraFrame, CameraReader, CameraRequest, Cameras, Chroma};

/// The colour of a picture: brightness, blue and red difference.
pub type Colour = [u8; 3];

/// The two colours [`FakeCameras`] shows, each for half a second.
pub const COLOURS: [Colour; 2] = [[81, 90, 240], [41, 240, 110]];

#[derive(Default)]
struct State {
    devices: Vec<DeviceInfo>,
    /// What opening answers instead of a camera.
    refuse: Option<CameraError>,
    /// What an open camera answers instead of a picture.
    end: Option<CameraError>,
    /// No pictures come.
    silent: bool,
    /// Opening does not answer.
    stuck: bool,
    /// The user was not yet asked for the camera, or did not answer.
    asking: bool,
    /// The only camera all of the above is about.
    about: Option<Option<String>>,
    /// No second one opens beside an open one.
    alone: bool,
    /// The pictures stand upright, as those of a phone.
    upright: bool,
    opened: Vec<CameraRequest>,
}

impl State {
    fn is_about(&self, request: &CameraRequest) -> bool {
        self.about.as_ref().is_none_or(|d| *d == request.device)
    }
}

/// Cameras that show a plain colour in the size asked for.
#[derive(Clone, Default)]
pub struct FakeCameras {
    state: Arc<Mutex<State>>,
    open: Arc<AtomicUsize>,
}

impl FakeCameras {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// The cameras listed.
    pub fn set_devices(&self, devices: Vec<DeviceInfo>) {
        self.state().devices = devices;
    }

    /// Opening fails with `error` from now on, or works.
    pub fn refuse(&self, error: Option<CameraError>) {
        self.state().refuse = error;
    }

    /// Every open camera ends with `error`, until this is `None` again.
    pub fn end(&self, error: Option<CameraError>) {
        self.state().end = error;
    }

    /// Open cameras give no pictures, or give them again.
    pub fn silence(&self, silent: bool) {
        self.state().silent = silent;
    }

    /// Opening waits from now on, or goes on.
    pub fn stick(&self, stuck: bool) {
        self.state().stuck = stuck;
    }

    /// The system asks the user for the camera from now on, or has its
    /// answer.
    pub fn ask(&self, asking: bool) {
        self.state().asking = asking;
    }

    /// What is set here concerns only this camera from now on; `None` is the
    /// one opened without a choice.
    pub fn only(&self, device: Option<&str>) {
        self.state().about = Some(device.map(str::to_owned));
    }

    /// Two cameras cannot be open at the same time from now on.
    pub fn one_at_a_time(&self) {
        self.state().alone = true;
    }

    /// The pictures swap their sides from now on, or lie down again.
    pub fn turn(&self, upright: bool) {
        self.state().upright = upright;
    }

    /// Every opening asked for so far.
    pub fn opened(&self) -> Vec<CameraRequest> {
        self.state().opened.clone()
    }

    /// How many are open now.
    pub fn open_now(&self) -> usize {
        self.open.load(Ordering::SeqCst)
    }
}

impl Cameras for FakeCameras {
    fn list(&self) -> Vec<DeviceInfo> {
        self.state().devices.clone()
    }

    fn asking(&self) -> bool {
        self.state().asking
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "stands in for a system call that blocks its own thread"
    )]
    fn open(&self, request: &CameraRequest) -> Result<Box<dyn CameraReader>, CameraError> {
        self.state().opened.push(request.clone());
        let hangs = |state: &State| state.stuck && state.is_about(request);
        while hangs(&self.state()) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let state = self.state();
        if let Some(error) = state.refuse.filter(|_| state.is_about(request)) {
            return Err(error);
        }
        if state.alone && self.open_now() > 0 {
            return Err(CameraError::Busy);
        }
        self.open.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Reader {
            cameras: self.clone(),
            request: request.clone(),
            count: 0,
        }))
    }
}

struct Reader {
    cameras: FakeCameras,
    request: CameraRequest,
    count: u32,
}

impl CameraReader for Reader {
    #[expect(
        clippy::disallowed_methods,
        reason = "stands in for a device that blocks its own thread"
    )]
    fn next(
        &mut self,
        wait: Duration,
        take: &mut dyn FnMut(CameraFrame<'_>),
    ) -> Result<bool, CameraError> {
        let every = Duration::from_secs(1) / self.request.fps.max(1);
        std::thread::sleep(every.min(wait));
        let (end, silent, upright) = {
            let state = self.cameras.state();
            let about = state.is_about(&self.request);
            (
                state.end.filter(|_| about),
                state.silent && about,
                state.upright,
            )
        };
        if let Some(error) = end {
            return Err(error);
        }
        if silent {
            return Ok(false);
        }
        let second = self.count / (self.request.fps / 2).max(1) % 2 == 1;
        self.count = self.count.wrapping_add(1);
        let [first, other] = COLOURS;
        let [y, u, v] = if second { other } else { first };
        let (width, height) = match (self.request.width, self.request.height) {
            (width, height) if upright => (height, width),
            lying => lying,
        };
        let (half_w, half_h) = (width.div_ceil(2) as usize, height.div_ceil(2) as usize);
        take(CameraFrame {
            width,
            height,
            y: &vec![y; width as usize * height as usize],
            y_stride: width as usize,
            chroma: Chroma::Interleaved {
                uv: &[u, v].repeat(half_w * half_h),
                uv_stride: half_w * 2,
            },
            full_range: false,
        });
        Ok(true)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.cameras.open.fetch_sub(1, Ordering::SeqCst);
    }
}
