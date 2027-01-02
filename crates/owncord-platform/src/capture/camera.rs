//! Cameras (design note `docs/architecture/voice-video.md`, D-282, D-283):
//! lists them and reads frames from one, over GStreamer on Linux, Media
//! Foundation on Windows and AVFoundation on the iPhone (D-717). Frames come
//! out as raw 4:2:0 pictures; what is sent, shown or scaled is up to the
//! caller.
//!
//! Every call here may block (opening a camera takes up to seconds), so a
//! caller gives a camera a thread of its own. A [`Camera`] stays on the
//! thread that opened it, and dropping it releases the device.

use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "ios")]
use ios as os;
#[cfg(not(any(windows, target_os = "linux", target_os = "ios")))]
mod other;
#[cfg(not(any(windows, target_os = "linux", target_os = "ios")))]
use other as os;

/// Which way a camera of a phone looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Facing {
    /// At the user.
    Front,
    /// Away from the user.
    Back,
}

/// One camera, colour cameras first in a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraDevice {
    /// What [`CameraRequest::device`] takes. Kept by the OS over a restart
    /// for a camera that stays in its socket.
    pub id: String,
    /// The name the OS gives it (not sanitised).
    pub name: String,
    /// It has only greyscale formats: a face-unlock sensor, which shares
    /// the colour camera's name and gives no usable picture.
    pub infrared: bool,
    /// Which way it looks, where the OS says so: on a phone.
    pub facing: Option<Facing>,
}

/// What to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraRequest {
    /// An id from [`cameras`]; `None`, or one that is not listed any more,
    /// opens the first camera.
    pub device: Option<String>,
    /// The largest picture wanted. The camera may give a larger one when it
    /// has no closer format.
    pub width: u32,
    /// See `width`.
    pub height: u32,
    /// Pictures per second.
    pub fps: u32,
}

/// Why a camera gives no pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CameraError {
    /// No camera is connected.
    #[error("no camera is connected")]
    NoCamera,
    /// The OS or its privacy settings keep the app from the camera.
    #[error("the system does not allow the camera")]
    Denied,
    /// Another app holds it.
    #[error("another app uses the camera")]
    Busy,
    /// Parts of the system the capture needs are not installed.
    #[error("the system lacks camera support")]
    Unsupported,
    /// It was unplugged or stopped.
    #[error("the camera stopped")]
    Gone,
    /// Anything else.
    #[error("the camera could not be used")]
    Failed,
}

/// One picture, borrowed from the camera for the length of a call. A row
/// starts every `*_stride` bytes and every plane holds all of its rows: the
/// chroma planes have half the width and height, rounded up.
#[derive(Debug, Clone, Copy)]
pub struct CameraFrame<'a> {
    /// Width in pixels, never 0.
    pub width: u32,
    /// Height in pixels, never 0.
    pub height: u32,
    /// Brightness.
    pub y: &'a [u8],
    /// Bytes per row of `y`.
    pub y_stride: usize,
    /// Colour.
    pub chroma: Chroma<'a>,
    /// The values go from 0 to 255, as in a JPEG picture, and not from 16 to
    /// 235 (colour: 240) as in video.
    pub full_range: bool,
}

/// The colour planes of a [`CameraFrame`].
#[derive(Debug, Clone, Copy)]
pub enum Chroma<'a> {
    /// Two planes (I420).
    Planar {
        /// Blue difference.
        u: &'a [u8],
        /// Bytes per row of `u`.
        u_stride: usize,
        /// Red difference.
        v: &'a [u8],
        /// Bytes per row of `v`.
        v_stride: usize,
    },
    /// One plane of U and V bytes in turn (NV12).
    Interleaved {
        /// The pairs.
        uv: &'a [u8],
        /// Bytes per row of `uv`.
        uv_stride: usize,
    },
}

impl<'a> CameraFrame<'a> {
    /// A frame in the range of video, only when each plane holds all of its
    /// rows.
    fn new(
        (width, height): (u32, u32),
        y: &'a [u8],
        y_stride: usize,
        chroma: Chroma<'a>,
    ) -> Option<Self> {
        let (w, h) = (usize::try_from(width).ok()?, usize::try_from(height).ok()?);
        let (half_w, half_h) = (w.div_ceil(2), h.div_ceil(2));
        let holds = |plane: &[u8], stride: usize, cols: usize, rows: usize| {
            stride >= cols
                && stride
                    .checked_mul(rows.saturating_sub(1))
                    .and_then(|start| start.checked_add(cols))
                    .is_some_and(|len| plane.len() >= len)
        };
        let whole = holds(y, y_stride, w, h)
            && match chroma {
                Chroma::Planar {
                    u,
                    u_stride,
                    v,
                    v_stride,
                } => holds(u, u_stride, half_w, half_h) && holds(v, v_stride, half_w, half_h),
                Chroma::Interleaved { uv, uv_stride } => holds(uv, uv_stride, half_w * 2, half_h),
            };
        (w > 0 && h > 0 && whole).then_some(Self {
            width,
            height,
            y,
            y_stride,
            chroma,
            full_range: false,
        })
    }
}

/// The cameras connected now. Blocks while the system is asked.
pub fn cameras() -> Result<Vec<CameraDevice>, CameraError> {
    let mut found = os::cameras()?;
    found.sort_by_key(|c| c.infrared);
    Ok(found)
}

/// Whether the user still has to say if the app may use the camera. The
/// first time, this makes the system ask, over the app. Only a phone asks so;
/// until the answer, [`Camera::open`] says [`CameraError::Denied`].
#[must_use]
pub fn asking() -> bool {
    #[cfg(target_os = "ios")]
    return os::asking();
    #[cfg(not(target_os = "ios"))]
    false
}

/// An open camera.
pub struct Camera(os::Reader);

impl std::fmt::Debug for Camera {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Camera")
    }
}

impl Camera {
    /// Opens the camera `request` names. The first picture can take seconds.
    pub fn open(request: &CameraRequest) -> Result<Self, CameraError> {
        let listed = cameras()?;
        let id = choose(&listed, request.device.as_deref()).ok_or(CameraError::NoCamera)?;
        os::Reader::open(id, request).map(Self)
    }

    /// Hands the next picture to `take`, waiting for it `wait` at most.
    /// `false` when none came. After an error the camera gives no more.
    pub fn next(
        &mut self,
        wait: Duration,
        take: &mut dyn FnMut(CameraFrame<'_>),
    ) -> Result<bool, CameraError> {
        self.0.next(wait, take)
    }
}

/// The camera to open: the one asked for while it is listed, else the first.
fn choose<'a>(listed: &'a [CameraDevice], asked: Option<&str>) -> Option<&'a str> {
    asked
        .and_then(|id| listed.iter().find(|c| c.id == id))
        .or_else(|| listed.first())
        .map(|c| c.id.as_str())
}

/// One format a camera offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mode {
    width: u32,
    height: u32,
    /// Pictures in 1000 seconds.
    millirate: u64,
    /// The pictures come as JPEG and have to be decoded.
    jpeg: bool,
}

impl Mode {
    fn millirate(numerator: u32, denominator: u32) -> u64 {
        u64::from(numerator) * 1000 / u64::from(denominator.max(1))
    }
}

/// The mode to capture in, as the current client chooses (J3vb/OwnCord
/// `Client/src-tauri/src/native_voice/camera.rs`, AGPL-3.0): left alone, a
/// webcam often takes its largest raw size, at five pictures a second. Best
/// first: one that reaches the rate asked for (else the fastest), then one
/// that covers the size with the fewest pixels (else the largest), then raw
/// over JPEG, then the lowest rate that still reaches the one asked for.
fn pick_mode(modes: &[Mode], request: &CameraRequest) -> Option<Mode> {
    let want = u64::from(request.fps.clamp(1, 120)) * 1000;
    let key = |m: &Mode| {
        // 29.97 counts as 30.
        let fast = m.millirate + 500 >= want;
        let covers = m.width >= request.width && m.height >= request.height;
        let area = u64::from(m.width) * u64::from(m.height);
        (
            fast,
            if fast { 0 } else { m.millirate },
            covers,
            if covers { u64::MAX - area } else { area },
            !m.jpeg,
            if fast { u64::MAX - m.millirate } else { 0 },
        )
    };
    modes.iter().copied().max_by_key(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str) -> CameraDevice {
        CameraDevice {
            id: id.to_owned(),
            name: id.to_uppercase(),
            infrared: false,
            facing: None,
        }
    }

    #[test]
    fn a_camera_that_is_gone_falls_back_to_the_first() {
        let listed = [device("a"), device("b")];
        assert_eq!(choose(&listed, Some("b")), Some("b"));
        assert_eq!(choose(&listed, Some("gone")), Some("a"));
        assert_eq!(choose(&listed, None), Some("a"));
        assert_eq!(choose(&[], Some("a")), None);
    }

    fn mode(width: u32, height: u32, fps: u32, jpeg: bool) -> Mode {
        Mode {
            width,
            height,
            millirate: Mode::millirate(fps, 1),
            jpeg,
        }
    }

    #[test]
    fn the_mode_reaches_the_rate_then_the_size_with_the_fewest_pixels() {
        let modes = [
            mode(1920, 1080, 5, false),
            mode(1920, 1080, 30, true),
            mode(1280, 720, 10, false),
            mode(1280, 720, 30, true),
            mode(1280, 720, 60, true),
            mode(640, 480, 30, false),
            mode(640, 480, 30, true),
        ];
        let ask = |width, height, fps| CameraRequest {
            device: None,
            width,
            height,
            fps,
        };
        for (request, want) in [
            (ask(1280, 720, 30), mode(1280, 720, 30, true)),
            (ask(1920, 1080, 30), mode(1920, 1080, 30, true)),
            (ask(3840, 2160, 30), mode(1920, 1080, 30, true)),
            (ask(640, 360, 15), mode(640, 480, 30, false)),
            (ask(1280, 720, 60), mode(1280, 720, 60, true)),
            // Nothing reaches it: the fastest.
            (ask(1280, 720, 120), mode(1280, 720, 60, true)),
        ] {
            assert_eq!(pick_mode(&modes, &request), Some(want), "{request:?}");
        }
        assert_eq!(pick_mode(&[], &ask(1, 1, 1)), None);
        // 30000/1001 is as good as 30.
        assert_eq!(Mode::millirate(30_000, 1001), 29_970);
    }

    #[test]
    fn a_frame_whose_planes_are_short_is_not_one() {
        let (y, uv) = ([0; 5 * 3], [0; 6 * 2]);
        let nv12 = |size, y_stride, uv_stride| {
            let chroma = Chroma::Interleaved { uv: &uv, uv_stride };
            CameraFrame::new(size, &y, y_stride, chroma).is_some()
        };
        assert!(nv12((5, 3), 5, 6));
        assert!(!nv12((5, 4), 5, 6), "a row short");
        assert!(!nv12((6, 3), 5, 6), "a stride below the width");
        assert!(!nv12((5, 3), 5, 7), "colour short");
        assert!(!nv12((0, 3), 5, 6));
        assert!(!nv12((5, 3), usize::MAX, 6));
    }
}
