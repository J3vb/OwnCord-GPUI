//! The front and the back camera over `AVFoundation` (D-717). The system
//! hands over each picture on a queue of its own, and only the newest is
//! kept: a reader that is slow gets fewer pictures, not late ones.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread as _, DefinedClass as _, define_class, msg_send};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceDiscoverySession,
    AVCaptureDeviceInput, AVCaptureDevicePosition, AVCaptureDeviceTypeBuiltInWideAngleCamera,
    AVCaptureOutput, AVCaptureSession, AVCaptureSessionPreset, AVCaptureSessionPreset1280x720,
    AVCaptureSessionPreset1920x1080, AVCaptureSessionPreset3840x2160, AVCaptureSessionPresetHigh,
    AVCaptureVideoDataOutput, AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaType,
    AVMediaTypeVideo,
};
use objc2_core_foundation::CFRetained;
use objc2_core_media::CMSampleBuffer;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
    CVPixelBufferGetHeight, CVPixelBufferGetHeightOfPlane, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

use super::{CameraDevice, CameraError, CameraFrame, CameraRequest, Chroma, Facing};

mod upright;

use upright::Upright;

/// A session that neither runs nor is interrupted for this long is over. One
/// that is interrupted, as by another app's camera, goes on by itself.
const OVER_AFTER: Duration = Duration::from_secs(3);

/// A camera is open in this app. The system runs one of the phone's cameras
/// at a time: a second session would stop the first without a word.
static IN_USE: AtomicBool = AtomicBool::new(false);

/// Says that the camera is free again when it is dropped.
struct InUse;

impl InUse {
    fn take() -> Result<Self, CameraError> {
        match IN_USE.swap(true, Ordering::AcqRel) {
            true => {
                tracing::info!(target: "owncord_platform", "this app still has a camera open");
                Err(CameraError::Busy)
            }
            false => Ok(Self),
        }
    }
}

impl Drop for InUse {
    fn drop(&mut self) {
        IN_USE.store(false, Ordering::Release);
    }
}

fn video() -> Result<&'static AVMediaType, CameraError> {
    // SAFETY: a constant of the system's library, which is linked.
    unsafe { AVMediaTypeVideo }.ok_or(CameraError::Unsupported)
}

/// The cameras with what they are, the front one first: it is what opens
/// without a choice.
fn listed() -> Result<Vec<(CameraDevice, Retained<AVCaptureDevice>)>, CameraError> {
    let video = video()?;
    // SAFETY: a constant of the system's library, which is linked.
    let wide = unsafe { AVCaptureDeviceTypeBuiltInWideAngleCamera };
    let mut found = Vec::new();
    for (position, facing) in [
        (AVCaptureDevicePosition::Front, Facing::Front),
        (AVCaptureDevicePosition::Back, Facing::Back),
    ] {
        // SAFETY: asks with constants of the library itself.
        let session = unsafe {
            AVCaptureDeviceDiscoverySession::discoverySessionWithDeviceTypes_mediaType_position(
                &NSArray::from_slice(&[wide]),
                Some(video),
                position,
            )
        };
        // SAFETY: only reads a property of the answer.
        let devices = unsafe { session.devices() };
        for device in devices {
            // SAFETY: only reads a property of the device.
            let id = unsafe { device.uniqueID() };
            // SAFETY: only reads a property of the device.
            let name = unsafe { device.localizedName() };
            let camera = CameraDevice {
                id: id.to_string(),
                name: name.to_string(),
                infrared: false,
                facing: Some(facing),
            };
            found.push((camera, device));
        }
    }
    Ok(found)
}

pub(super) fn cameras() -> Result<Vec<CameraDevice>, CameraError> {
    autoreleasepool(|_| Ok(listed()?.into_iter().map(|(camera, _)| camera).collect()))
}

fn permission(video: &AVMediaType) -> AVAuthorizationStatus {
    // SAFETY: `video` is one of the two kinds the system answers for.
    unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) }
}

pub(super) fn asking() -> bool {
    static ASKED: AtomicBool = AtomicBool::new(false);

    let Ok(video) = video() else {
        return false;
    };
    if permission(video) != AVAuthorizationStatus::NotDetermined {
        return false;
    }
    if !ASKED.swap(true, Ordering::AcqRel) {
        // The system itself has the answer afterwards.
        let answered = RcBlock::new(|_: Bool| ASKED.store(false, Ordering::Release));
        // SAFETY: the system keeps the block for as long as it needs it, and
        // the block may run on every thread: all it touches is an atomic.
        unsafe {
            AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &answered);
        }
    }
    true
}

/// A picture of the system. Its memory goes back to the camera when it is
/// dropped.
struct Picture(CFRetained<CVPixelBuffer>);

// SAFETY: a pixel buffer may be kept, locked and let go on every thread, and
// this one has a single owner: whoever takes it out of `Newest`.
unsafe impl Send for Picture {}

impl Picture {
    /// Hands the pixels to `take`. Whether they could be read.
    fn give(&self, take: &mut dyn FnMut(CameraFrame<'_>)) -> bool {
        let buffer = &*self.0;
        if CVPixelBufferGetPixelFormatType(buffer)
            != kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        {
            return false;
        }
        // SAFETY: a live buffer, unlocked below with the same flags.
        let locked =
            unsafe { CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) };
        if locked != 0 {
            return false;
        }
        let given = self.frame().map(take).is_some();
        // SAFETY: locked above with the same flags, and nothing of `frame`
        // is left.
        unsafe { CVPixelBufferUnlockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) };
        given
    }

    /// The pixels of a buffer that is locked for as long as they are used.
    fn frame(&self) -> Option<CameraFrame<'_>> {
        let buffer = &*self.0;
        let plane = |at: usize| {
            let start = CVPixelBufferGetBaseAddressOfPlane(buffer, at).cast_const();
            let stride = CVPixelBufferGetBytesPerRowOfPlane(buffer, at);
            let len = stride.checked_mul(CVPixelBufferGetHeightOfPlane(buffer, at))?;
            Some((bytes(start, len)?, stride))
        };
        let size = (
            u32::try_from(CVPixelBufferGetWidth(buffer)).ok()?,
            u32::try_from(CVPixelBufferGetHeight(buffer)).ok()?,
        );
        let (y, y_stride) = plane(0)?;
        let (uv, uv_stride) = plane(1)?;
        CameraFrame::new(size, y, y_stride, Chroma::Interleaved { uv, uv_stride })
    }
}

/// The `len` bytes of a plane at `start`, which the caller keeps locked.
fn bytes<'a>(start: *const c_void, len: usize) -> Option<&'a [u8]> {
    if start.is_null() || isize::try_from(len).is_err() {
        return None;
    }
    // SAFETY: a plane of a locked buffer has its rows of `stride` bytes one
    // after the other, and nobody writes to it: the camera fills a buffer
    // before it hands it over.
    Some(unsafe { std::slice::from_raw_parts(start.cast(), len) })
}

/// The last picture that came and was not read yet.
#[derive(Default)]
struct Newest {
    picture: Mutex<Option<Picture>>,
    came: Condvar,
}

impl Newest {
    fn put(&self, picture: Picture) {
        let mut held = self.picture.lock().unwrap_or_else(PoisonError::into_inner);
        let before = held.replace(picture);
        drop(held);
        drop(before);
        self.came.notify_one();
    }

    fn wait(&self, wait: Duration) -> Option<Picture> {
        let held = self.picture.lock().unwrap_or_else(PoisonError::into_inner);
        let waited = (self.came).wait_timeout_while(held, wait, |picture| picture.is_none());
        let (mut held, _) = waited.unwrap_or_else(PoisonError::into_inner);
        held.take()
    }
}

define_class!(
    // SAFETY: `NSObject` asks nothing of what inherits from it, and this has
    // no `Drop` of its own.
    #[unsafe(super(NSObject))]
    #[name = "OwnCordCameraPictures"]
    #[ivars = Arc<Newest>]
    struct Pictures;

    // SAFETY: asks nothing.
    unsafe impl NSObjectProtocol for Pictures {}

    // SAFETY: the method has the signature of the protocol.
    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Pictures {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn came(
            &self,
            _output: &AVCaptureOutput,
            sample: &CMSampleBuffer,
            _connection: &AVCaptureConnection,
        ) {
            // SAFETY: a live sample; the picture is kept beyond the call.
            if let Some(picture) = unsafe { sample.image_buffer() } {
                self.ivars().put(Picture(picture));
            }
        }
    }
);

impl Pictures {
    fn new(newest: Arc<Newest>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(newest);
        // SAFETY: the initialiser of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }
}

/// The presets for a picture of `width` by `height`, best first. The
/// smallest is that of 720p: the caller makes its pictures smaller, and the
/// presets below it have another shape.
fn presets(width: u32, height: u32) -> [&'static AVCaptureSessionPreset; 4] {
    // SAFETY: constants of the system's library, which is linked.
    let (hd, full, most, any) = unsafe {
        (
            AVCaptureSessionPreset1280x720,
            AVCaptureSessionPreset1920x1080,
            AVCaptureSessionPreset3840x2160,
            AVCaptureSessionPresetHigh,
        )
    };
    if width > 1920 || height > 1080 {
        [most, full, hd, any]
    } else if width > 1280 || height > 720 {
        [full, hd, any, any]
    } else {
        [hd, any, any, any]
    }
}

pub(super) struct Reader {
    session: Retained<AVCaptureSession>,
    output: Retained<AVCaptureVideoDataOutput>,
    /// Where the output hands over its pictures.
    queue: DispatchRetained<DispatchQueue>,
    /// The output itself does not keep it.
    _pictures: Retained<Pictures>,
    newest: Arc<Newest>,
    upright: Upright,
    /// Since when the session neither runs nor is interrupted.
    still: Option<Instant>,
    /// Let go last, after the session stopped.
    _in_use: InUse,
}

impl Reader {
    pub(super) fn open(id: &str, request: &CameraRequest) -> Result<Self, CameraError> {
        autoreleasepool(|_| Self::start(id, request))
    }

    fn start(id: &str, request: &CameraRequest) -> Result<Self, CameraError> {
        let video = video()?;
        if permission(video) != AVAuthorizationStatus::Authorized {
            return Err(CameraError::Denied);
        }
        let in_use = InUse::take()?;
        let device = listed()?.into_iter().find(|(camera, _)| camera.id == id);
        let (_, device) = device.ok_or(CameraError::Gone)?;
        // SAFETY: a device the system just listed.
        let input = unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(&device) };
        let input = input.map_err(|e| {
            tracing::info!(target: "owncord_platform", code = e.code(), "camera error");
            CameraError::Failed
        })?;

        // SAFETY: takes nothing.
        let session = unsafe { AVCaptureSession::new() };
        // SAFETY: a session of our own. The app has a sound session already,
        // which a camera without a microphone must leave alone.
        unsafe { session.setAutomaticallyConfiguresApplicationAudioSession(false) };
        // SAFETY: an input that is in no session yet.
        if !unsafe { session.canAddInput(&input) } {
            return Err(CameraError::Failed);
        }
        // SAFETY: the session said that it takes it.
        unsafe { session.addInput(&input) };
        // SAFETY: only asks the session.
        let takes =
            |preset: &&AVCaptureSessionPreset| unsafe { session.canSetSessionPreset(preset) };
        let preset = presets(request.width, request.height)
            .into_iter()
            .find(takes);
        if let Some(preset) = preset {
            // SAFETY: the session said that it takes it.
            unsafe { session.setSessionPreset(preset) };
        }

        let newest = Arc::new(Newest::default());
        let pictures = Pictures::new(Arc::clone(&newest));
        let queue = DispatchQueue::new("com.owncord.native.camera", DispatchQueueAttr::SERIAL);
        let output = output(&pictures, &queue);
        // SAFETY: an output that is in no session yet.
        if !unsafe { session.canAddOutput(&output) } {
            return Err(CameraError::Failed);
        }
        // SAFETY: the session said that it takes it.
        unsafe { session.addOutput(&output) };

        // From here on `Drop` stops the session.
        let mut reader = Self {
            session,
            output,
            queue,
            _pictures: pictures,
            newest,
            upright: Upright::ask(),
            still: None,
            _in_use: in_use,
        };
        reader.turn();
        // SAFETY: a session that is set up. It blocks until the camera runs,
        // which this thread is for.
        unsafe { reader.session.startRunning() };
        Ok(reader)
    }

    /// Keeps the pictures upright when the phone was turned.
    fn turn(&mut self) {
        let Ok(video) = video() else {
            return;
        };
        // SAFETY: only asks the output.
        if let Some(connection) = unsafe { self.output.connectionWithMediaType(video) } {
            self.upright.keep(&connection);
        }
    }

    pub(super) fn next(
        &mut self,
        wait: Duration,
        take: &mut dyn FnMut(CameraFrame<'_>),
    ) -> Result<bool, CameraError> {
        autoreleasepool(|_| {
            self.turn();
            if let Some(picture) = self.newest.wait(wait) {
                self.still = None;
                return Ok(picture.give(take));
            }
            // SAFETY: only asks the session.
            let runs = unsafe { self.session.isRunning() };
            // SAFETY: only asks the session.
            if runs || unsafe { self.session.isInterrupted() } {
                self.still = None;
            } else if self.still.get_or_insert_with(Instant::now).elapsed() >= OVER_AFTER {
                return Err(CameraError::Gone);
            }
            Ok(false)
        })
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        autoreleasepool(|_| {
            // SAFETY: no delegate and no queue is what ends the pictures.
            unsafe { self.output.setSampleBufferDelegate_queue(None, None) };
            // SAFETY: stops a session of our own, and blocks until it did.
            unsafe { self.session.stopRunning() };
            // What was still being handed over is done after this.
            self.queue.exec_sync(|| {});
        });
    }
}

/// An output that hands its pictures to `pictures`, and none that is late.
fn output(pictures: &Pictures, queue: &DispatchQueue) -> Retained<AVCaptureVideoDataOutput> {
    // SAFETY: takes nothing.
    let output = unsafe { AVCaptureVideoDataOutput::new() };
    // SAFETY: a constant of the system's library, which is linked.
    let key: &NSString = unsafe { kCVPixelBufferPixelFormatTypeKey }.as_ref();
    let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
    let format: &AnyObject = &format;
    let settings = NSDictionary::from_slices(&[key], &[format]);
    // SAFETY: the key takes a number, and every camera has this format.
    unsafe { output.setVideoSettings(Some(&settings)) };
    // SAFETY: takes no pointers.
    unsafe { output.setAlwaysDiscardsLateVideoFrames(true) };
    // SAFETY: the queue runs one call at a time, as the output asks, and the
    // reader keeps `pictures` until it took it away again and the queue is
    // done with it.
    unsafe {
        output.setSampleBufferDelegate_queue(Some(ProtocolObject::from_ref(pictures)), Some(queue));
    }
    output
}
