//! Turns the camera's pictures the way the app stands on the screen.
#![expect(
    deprecated,
    reason = "what follows both is not there before iOS 16 and 17, and the app starts on 15"
)]

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;
use objc2_av_foundation::{AVCaptureConnection, AVCaptureVideoOrientation};
use objc2_ui_kit::{UIApplication, UIInterfaceOrientation, UIWindowScene};

/// How often the app is asked how it stands.
const ASK_EVERY: Duration = Duration::from_secs(1);

/// How long an opening camera waits for the first answer: turned a moment
/// later, its pictures would change their shape.
const FIRST_WITHIN: Duration = Duration::from_millis(500);

/// How the app stood when it was last asked, as a [`UIInterfaceOrientation`].
static STANDS: AtomicIsize = AtomicIsize::new(UIInterfaceOrientation::Portrait.0);

/// The main thread still has to answer.
static ASKED: AtomicBool = AtomicBool::new(false);

/// Asks on the main thread, the only one that knows.
fn ask() {
    if ASKED.swap(true, Ordering::AcqRel) {
        return;
    }
    DispatchQueue::main().exec_async(|| {
        if let Some(main) = MainThreadMarker::new()
            && let Some(now) = stands(main)
        {
            STANDS.store(now.0, Ordering::Release);
        }
        ASKED.store(false, Ordering::Release);
    });
}

fn stands(main: MainThreadMarker) -> Option<UIInterfaceOrientation> {
    let scenes = UIApplication::sharedApplication(main).connectedScenes();
    let scene = scenes
        .iter()
        .find_map(|s| s.downcast::<UIWindowScene>().ok())?;
    Some(scene.interfaceOrientation())
}

/// What turns the pictures for an app that stands like this. Both name the
/// side of the home button.
fn turned(stands: UIInterfaceOrientation) -> Option<AVCaptureVideoOrientation> {
    Some(match stands {
        UIInterfaceOrientation::Portrait => AVCaptureVideoOrientation::Portrait,
        UIInterfaceOrientation::PortraitUpsideDown => AVCaptureVideoOrientation::PortraitUpsideDown,
        UIInterfaceOrientation::LandscapeLeft => AVCaptureVideoOrientation::LandscapeLeft,
        UIInterfaceOrientation::LandscapeRight => AVCaptureVideoOrientation::LandscapeRight,
        _ => return None,
    })
}

/// How the pictures of one open camera are turned.
pub(super) struct Upright {
    asked: Instant,
    set: Option<AVCaptureVideoOrientation>,
}

impl Upright {
    /// Asks how the app stands, and waits a moment for the answer.
    pub(super) fn ask() -> Self {
        ask();
        let asked = Instant::now();
        while ASKED.load(Ordering::Acquire) && asked.elapsed() < FIRST_WITHIN {
            std::thread::park_timeout(Duration::from_millis(5));
        }
        Self { asked, set: None }
    }

    /// Turns what comes over `connection`, when the app was turned.
    pub(super) fn keep(&mut self, connection: &AVCaptureConnection) {
        if self.asked.elapsed() >= ASK_EVERY {
            self.asked = Instant::now();
            ask();
        }
        let now = turned(UIInterfaceOrientation(STANDS.load(Ordering::Acquire)));
        let Some(now) = now.filter(|now| self.set != Some(*now)) else {
            return;
        };
        if self.set.is_none() {
            as_others_see(connection);
        }
        self.set = Some(now);
        // SAFETY: only asks the connection.
        if unsafe { connection.isVideoOrientationSupported() } {
            // SAFETY: the connection said that it turns pictures.
            unsafe { connection.setVideoOrientation(now) };
        }
    }
}

/// The front camera's pictures are not mirrored: the user's own view does
/// that, and the others read what is held before the camera.
fn as_others_see(connection: &AVCaptureConnection) {
    // SAFETY: only asks the connection.
    if unsafe { connection.isVideoMirroringSupported() } {
        // SAFETY: takes no pointers; needed before the next call.
        unsafe { connection.setAutomaticallyAdjustsVideoMirroring(false) };
        // SAFETY: the connection said that it mirrors, and that is ours now.
        unsafe { connection.setVideoMirrored(false) };
    }
}
