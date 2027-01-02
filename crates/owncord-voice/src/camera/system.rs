//! The cameras the operating system knows: their list and their pictures.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use owncord_voice_api::{DeviceId, DeviceInfo, DeviceKind, Facing};

use super::{CameraError, CameraFrame, CameraReader, CameraRequest, Cameras};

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

    fn asking(&self) -> bool {
        owncord_platform::camera::asking()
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
pub(super) fn infos(mut found: Vec<owncord_platform::camera::CameraDevice>) -> Vec<DeviceInfo> {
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
            facing: c.facing.map(|facing| match facing {
                owncord_platform::camera::Facing::Front => Facing::Front,
                owncord_platform::camera::Facing::Back => Facing::Back,
            }),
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

pub(super) fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}
