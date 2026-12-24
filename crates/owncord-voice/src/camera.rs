//! This computer's camera: a thread of its own opens it, paces and scales
//! its pictures and hands them to the call and to the screen.
//!
//! The rules follow the current client (J3vb/OwnCord
//! `Client/src-tauri/src/native_voice/camera.rs`, AGPL-3.0).

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use livekit::webrtc::prelude::I420Buffer;
pub use owncord_platform::camera::{CameraError, CameraFrame, CameraRequest, Chroma};
use owncord_voice_api::{
    CameraProblem, CameraQuality, DeviceId, DeviceInfo, DeviceKind, PictureSize,
};
use tokio::sync::watch;

use crate::outlets::{Outlets, PictureSink};
use crate::video::TrackFrames;

/// The longest a camera may take for its first picture.
const FIRST_PICTURE: Duration = Duration::from_secs(10);

/// The longest the camera before it may take to close: a driver that hangs
/// holds up no other camera.
const CLOSE_WAIT: Duration = Duration::from_secs(3);

/// After this long without a picture the camera counts as stalled, which is
/// logged (the current client's `cameraStallWatchdog.ts`).
const STALLED_AFTER: Duration = Duration::from_secs(2);

/// How often a waiting capture looks whether it should stop.
const LOOK_EVERY: Duration = Duration::from_millis(200);

/// Pictures below this size are not taken: nothing a camera gives.
const SMALLEST_SIDE: u32 = 2;

/// The cameras of this computer. The calls may block, so each open camera
/// lives on a thread of its own.
pub trait Cameras: Send + Sync + 'static {
    /// The cameras connected now; the last known ones when the system does
    /// not answer in time. Off the UI thread.
    fn list(&self) -> Vec<DeviceInfo>;
    /// Opens one.
    ///
    /// # Errors
    ///
    /// Why it cannot be used.
    fn open(&self, request: &CameraRequest) -> Result<Box<dyn CameraReader>, CameraError>;
}

/// An open camera; dropping it releases the device.
pub trait CameraReader {
    /// Hands the next picture to `take`, waiting for it `wait` at most;
    /// `false` when none came.
    ///
    /// # Errors
    ///
    /// The camera gives no more pictures.
    fn next(
        &mut self,
        wait: Duration,
        take: &mut dyn FnMut(CameraFrame<'_>),
    ) -> Result<bool, CameraError>;
}

/// How long the system is waited for.
const LIST_WAIT: Duration = Duration::from_secs(3);

/// The cameras the operating system knows.
#[derive(Default)]
pub struct SystemCameras {
    known: Arc<(Mutex<Vec<DeviceInfo>>, Condvar)>,
    asking: Arc<AtomicBool>,
    /// The listing now asked for was already waited for in vain.
    slow: AtomicBool,
}

/// Ends the listing, also one that panics.
struct Asked {
    known: Arc<(Mutex<Vec<DeviceInfo>>, Condvar)>,
    asking: Arc<AtomicBool>,
}

impl Drop for Asked {
    fn drop(&mut self) {
        let _held = lock(&self.known.0);
        self.asking.store(false, Ordering::Release);
        self.known.1.notify_all();
    }
}

impl fmt::Debug for SystemCameras {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SystemCameras").finish_non_exhaustive()
    }
}

impl Cameras for SystemCameras {
    fn list(&self) -> Vec<DeviceInfo> {
        if !self.asking.swap(true, Ordering::AcqRel) {
            self.slow.store(false, Ordering::Release);
            let listing = Asked {
                known: self.known.clone(),
                asking: self.asking.clone(),
            };
            let asked = std::thread::Builder::new()
                .name("oc-cameras".into())
                .spawn(move || {
                    if let Ok(found) = owncord_platform::camera::cameras() {
                        *lock(&listing.known.0) = infos(found);
                    }
                });
            if asked.is_err() {
                self.asking.store(false, Ordering::Release);
            }
        }
        let waited = self
            .known
            .1
            .wait_timeout_while(lock(&self.known.0), LIST_WAIT, |_| {
                self.asking.load(Ordering::Acquire) && !self.slow.load(Ordering::Acquire)
            });
        let (held, waited) = waited.unwrap_or_else(PoisonError::into_inner);
        if waited.timed_out() {
            self.slow.store(true, Ordering::Release);
        }
        held.clone()
    }

    fn open(&self, request: &CameraRequest) -> Result<Box<dyn CameraReader>, CameraError> {
        let camera = owncord_platform::camera::Camera::open(request)?;
        Ok(Box::new(SystemReader(camera)))
    }
}

/// The first one is what opens without a choice. An infrared sensor, which
/// logs people in by their face, is no choice beside a real camera (D-282),
/// and cameras with the same name are numbered (the current client's
/// `native/devices.ts`): V4L2 cuts a name at 31 characters.
fn infos(mut found: Vec<owncord_platform::camera::CameraDevice>) -> Vec<DeviceInfo> {
    if found.iter().any(|c| !c.infrared) {
        found.retain(|c| !c.infrared);
    }
    let names: Vec<_> = found.iter().map(|c| c.name.clone()).collect();
    let same = |name: &str, among: &[String]| among.iter().filter(|n| *n == name).count();
    let device = |(i, c): (usize, owncord_platform::camera::CameraDevice)| {
        let name = match same(&c.name, &names) {
            0 | 1 => c.name.into(),
            _ => {
                let before = same(&c.name, names.get(..i).unwrap_or_default());
                format!("{} ({})", c.name, before + 1).into()
            }
        };
        DeviceInfo {
            id: DeviceId(c.id.into()),
            name,
            kind: DeviceKind::Camera,
            is_default: i == 0,
        }
    };
    found.into_iter().enumerate().map(device).collect()
}

struct SystemReader(owncord_platform::camera::Camera);

impl CameraReader for SystemReader {
    fn next(
        &mut self,
        wait: Duration,
        take: &mut dyn FnMut(CameraFrame<'_>),
    ) -> Result<bool, CameraError> {
        self.0.next(wait, take)
    }
}

/// A user's words for `error`.
pub(crate) fn problem(error: CameraError) -> CameraProblem {
    match error {
        CameraError::NoCamera => CameraProblem::NoCamera,
        CameraError::Denied => CameraProblem::Denied,
        CameraError::Busy => CameraProblem::Busy,
        CameraError::Unsupported => CameraProblem::Unsupported,
        CameraError::Gone => CameraProblem::Stopped,
        _ => CameraProblem::Failed,
    }
}

/// The largest picture and the rate of a quality.
pub(crate) fn shape(quality: CameraQuality) -> (PictureSize, u32) {
    let (width, height, fps) = match quality {
        CameraQuality::Low => (640, 360, 15),
        CameraQuality::Medium => (1280, 720, 30),
        CameraQuality::High => (1920, 1080, 30),
        CameraQuality::Source => (3840, 2160, 30),
    };
    (PictureSize { width, height }, fps)
}

/// Which camera, and in what quality.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaptureRequest {
    pub(crate) device: Option<DeviceId>,
    pub(crate) quality: CameraQuality,
}

/// How a capture does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureState {
    /// The camera opens; no picture yet.
    Opening,
    /// Pictures of this size come.
    Running(PictureSize),
    /// It opened, gave no picture in time and ended.
    Silent,
    /// It ended by itself.
    Ended(CameraProblem),
}

/// A running capture. Dropping it asks the thread to end, without waiting.
pub(crate) struct Capture {
    pub(crate) request: CaptureRequest,
    state: watch::Receiver<CaptureState>,
    /// The thread's end was seen.
    over: bool,
    outlets: Arc<Outlets>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    /// Opens a camera on a new thread, once the threads of `previous`, which
    /// may hold the same device, have [`closed`] it.
    pub(crate) fn start(
        cameras: Arc<dyn Cameras>,
        request: CaptureRequest,
        previous: impl IntoIterator<Item = JoinHandle<()>>,
    ) -> Self {
        let (told, state) = watch::channel(CaptureState::Opening);
        let outlets = Arc::<Outlets>::default();
        let stop = Arc::<AtomicBool>::default();
        let job = Job {
            cameras,
            request: request.clone(),
            outlets: outlets.clone(),
            stop: stop.clone(),
            told,
        };
        let previous: Vec<_> = previous.into_iter().collect();
        let thread = std::thread::Builder::new()
            .name("oc-camera".into())
            .spawn(move || {
                if !closed(&previous) {
                    tracing::warn!(target: "owncord_voice", "the camera before this one hangs");
                }
                job.run();
            });
        if let Err(e) = &thread {
            tracing::warn!(target: "owncord_voice", error = %e, "camera thread did not start");
        }
        Self {
            request,
            state,
            over: false,
            outlets,
            stop,
            thread: thread.ok(),
        }
    }

    /// How it does now.
    pub(crate) fn state(&self) -> CaptureState {
        let state = *self.state.borrow();
        // The thread ends without a word only when it never ran or failed.
        let running = matches!(state, CaptureState::Opening | CaptureState::Running(_));
        if running && self.state.has_changed().is_err() {
            return CaptureState::Ended(CameraProblem::Failed);
        }
        state
    }

    /// Waits for another state; pending once the last one was seen.
    pub(crate) async fn changed(&mut self) {
        if self.over {
            return std::future::pending().await;
        }
        // The thread's end is a state too, also one without a word.
        self.over = self.state.changed().await.is_err();
    }

    /// Sends the pictures to `sink` from now on, or nowhere.
    pub(crate) fn send_to(&self, sink: Option<Arc<dyn PictureSink>>) {
        self.outlets.send_to(sink);
    }

    /// Shows the pictures on these tracks from now on.
    pub(crate) fn show_on(&self, tracks: Vec<TrackFrames>) {
        self.outlets.show_on(tracks);
    }

    /// Asks it to end. The thread, which holds the camera until it does.
    pub(crate) fn end(mut self) -> Option<JoinHandle<()>> {
        self.stop.store(true, Ordering::Release);
        self.outlets.clear();
        self.thread.take()
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// Waits until these threads of captures ended, [`CLOSE_WAIT`] at most.
/// Whether they did.
pub(crate) fn closed(threads: &[JoinHandle<()>]) -> bool {
    let until = Instant::now() + CLOSE_WAIT;
    while !threads.iter().all(JoinHandle::is_finished) {
        if Instant::now() >= until {
            return false;
        }
        std::thread::park_timeout(Duration::from_millis(10));
    }
    true
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The capture thread's side.
struct Job {
    cameras: Arc<dyn Cameras>,
    request: CaptureRequest,
    outlets: Arc<Outlets>,
    stop: Arc<AtomicBool>,
    told: watch::Sender<CaptureState>,
}

impl Job {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn run(self) {
        if self.stopped() {
            return;
        }
        if let Err(state) = self.capture() {
            self.told.send_replace(state);
        }
    }

    /// Captures until it is stopped, or the state it ends in by itself.
    fn capture(&self) -> Result<(), CaptureState> {
        let ended = |error: CameraError| {
            tracing::info!(target: "owncord_voice", %error, "the camera ended");
            CaptureState::Ended(problem(error))
        };
        let (largest, fps) = shape(self.request.quality);
        let request = CameraRequest {
            device: self.request.device.as_ref().map(|d| d.0.to_string()),
            width: largest.width,
            height: largest.height,
            fps,
        };
        let mut camera = self.cameras.open(&request).map_err(ended)?;
        let mut pace = Pace::new(fps);
        let mut last = Instant::now();
        let mut stalled = false;
        while !self.stopped() {
            let mut take = |frame: CameraFrame<'_>| {
                if pace.takes(Instant::now()) {
                    self.picture(&frame, largest);
                }
            };
            let came = camera.next(LOOK_EVERY, &mut take).map_err(ended)?;
            let silent = last.elapsed();
            if came {
                if stalled {
                    let gap_ms = u64::try_from(silent.as_millis()).unwrap_or(u64::MAX);
                    tracing::info!(target: "owncord_voice", gap_ms, "the camera gives pictures again");
                }
                stalled = false;
                last = Instant::now();
            } else if *self.told.borrow() == CaptureState::Opening {
                if silent >= FIRST_PICTURE {
                    tracing::info!(target: "owncord_voice", "the camera gave no picture");
                    return Err(CaptureState::Silent);
                }
            } else if silent >= STALLED_AFTER && !stalled {
                stalled = true;
                tracing::warn!(target: "owncord_voice", "the camera gives no pictures");
            }
        }
        Ok(())
    }

    fn picture(&self, frame: &CameraFrame<'_>, largest: PictureSize) {
        let Some(buffer) = i420(frame, largest) else {
            return;
        };
        let (width, height) = {
            let buffer: &dyn livekit::webrtc::prelude::VideoBuffer = &buffer;
            (buffer.width(), buffer.height())
        };
        let running = CaptureState::Running(PictureSize { width, height });
        self.told.send_if_modified(|state| {
            let changed = *state != running;
            *state = running;
            changed
        });
        self.outlets.give(buffer);
    }
}

/// Lets through at most a rate of pictures, evenly.
struct Pace {
    every: Duration,
    /// When the next one is due.
    due: Option<Instant>,
}

impl Pace {
    fn new(fps: u32) -> Self {
        Self {
            every: Duration::from_secs(1) / fps.max(1),
            due: None,
        }
    }

    fn takes(&mut self, now: Instant) -> bool {
        // A camera's own clock wavers: a little early is on time.
        let early = self.every / 4;
        match self.due {
            Some(due) if now + early < due => false,
            // Late by a whole picture: starts over, without a burst.
            Some(due) if now < due + self.every => {
                self.due = Some(due + self.every);
                true
            }
            _ => {
                self.due = Some(now + self.every);
                true
            }
        }
    }
}

/// `sent` made to fit in `largest` with its own shape, in even numbers as the
/// video formats need; never enlarged.
fn fitted(sent: PictureSize, largest: PictureSize) -> PictureSize {
    let (w, h) = (u64::from(sent.width), u64::from(sent.height));
    let (max_w, max_h) = (u64::from(largest.width), u64::from(largest.height));
    let (w, h) = if w <= max_w && h <= max_h {
        (w, h)
    } else if w * max_h >= h * max_w {
        (max_w, h * max_w / w.max(1))
    } else {
        (w * max_h / h.max(1), max_h)
    };
    let even = |v: u64| (u32::try_from(v).unwrap_or(u32::MAX) & !1).max(SMALLEST_SIDE);
    PictureSize {
        width: even(w),
        height: even(h),
    }
}

/// The camera's picture as a frame of its own, at most `largest`.
fn i420(frame: &CameraFrame<'_>, largest: PictureSize) -> Option<I420Buffer> {
    if frame.width < SMALLEST_SIDE || frame.height < SMALLEST_SIDE {
        return None;
    }
    let mut out = I420Buffer::new(frame.width, frame.height);
    copy(frame, &mut out);
    let sent = PictureSize {
        width: frame.width,
        height: frame.height,
    };
    let size = fitted(sent, largest);
    if size == sent {
        return Some(out);
    }
    Some(out.scale(
        i32::try_from(size.width).ok()?,
        i32::try_from(size.height).ok()?,
    ))
}

/// Copies the planes of `frame` into `out`, which has its size.
fn copy(frame: &CameraFrame<'_>, out: &mut I420Buffer) {
    let (y_to, u_to, v_to) = out.strides();
    let (y, u, v) = out.data_mut();
    rows(frame.y, frame.y_stride, y, y_to, frame.width as usize);
    let half = frame.width.div_ceil(2) as usize;
    match frame.chroma {
        Chroma::Planar {
            u: from_u,
            u_stride,
            v: from_v,
            v_stride,
        } => {
            rows(from_u, u_stride, u, u_to, half);
            rows(from_v, v_stride, v, v_to, half);
        }
        Chroma::Interleaved { uv, uv_stride } => {
            let to = u
                .chunks_mut((u_to as usize).max(1))
                .zip(v.chunks_mut((v_to as usize).max(1)));
            for (from, (u, v)) in uv.chunks(uv_stride.max(1)).zip(to) {
                let (pairs, _) = from.as_chunks::<2>();
                for (([from_u, from_v], u), v) in pairs.iter().take(half).zip(u).zip(v) {
                    (*u, *v) = (*from_u, *from_v);
                }
            }
        }
    }
    if frame.full_range {
        limit(y, 220, 4224);
        limit(u, 225, 4096);
        limit(v, 225, 4096);
    }
}

/// Takes a plane from the range of JPEG, 0 to 255, to that of video, 16 to
/// 235 or 240, which everybody who shows a picture of the call takes it for.
/// `times` and `plus` are in 256ths and stay below 65536 for every value.
fn limit(plane: &mut [u8], times: u16, plus: u16) {
    for value in plane {
        let [whole, _] = (u16::from(*value) * times + plus).to_be_bytes();
        *value = whole;
    }
}

/// Copies `width` bytes of every row.
fn rows(from: &[u8], from_stride: usize, to: &mut [u8], to_stride: u32, width: usize) {
    let to = to.chunks_mut((to_stride as usize).max(1));
    for (from, to) in from.chunks(from_stride.max(1)).zip(to) {
        if let (Some(from), Some(to)) = (from.get(..width), to.get_mut(..width)) {
            to.copy_from_slice(from);
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod fake;
#[cfg(test)]
mod tests;
