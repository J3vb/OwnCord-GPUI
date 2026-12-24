//! Shared screens (`docs/screen-share.md`, D-290): the screens and windows
//! that can be shared, and a [`Share`] that captures one, scales it and gives
//! it back as H.264 made by the graphics card, or as pictures. What is sent
//! and at which rate is up to the caller. On Linux there are only pictures
//! for now.
//!
//! Only the system's own capture is used: nothing is put into another
//! process, its memory is not read, and no higher rights are asked for.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::taskbar::NativeWindow;

#[cfg(any(windows, test))]
mod annexb;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(windows, target_os = "linux", test))]
mod listing;
#[cfg(any(windows, target_os = "linux", test))]
#[cfg_attr(
    not(any(windows, test)),
    expect(dead_code, reason = "Linux needs a part")
)]
mod pace;
#[cfg_attr(
    not(any(windows, test)),
    expect(dead_code, reason = "the others need a part")
)]
mod rules;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(not(any(windows, target_os = "linux")))]
mod unsupported;
#[cfg(not(any(windows, target_os = "linux")))]
use unsupported as os;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;

/// A picture size in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    /// Pixels from left to right.
    pub width: u32,
    /// Pixels from top to bottom.
    pub height: u32,
}

/// Which screen or window, while it exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceId {
    /// A screen.
    Screen {
        /// The system's handle.
        monitor: u64,
    },
    /// A window.
    Window {
        /// The system's handle.
        window: u64,
        /// The process it belongs to: a handle that went to another app
        /// since the listing is refused.
        process: u32,
    },
    /// What the user picks in the desktop's own dialog, which opens when the
    /// share starts (Wayland): no app may list screens and windows there.
    Portal {
        /// Another number is another question.
        ask: u32,
    },
}

/// Something that can be shared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// What [`Request::source`] takes.
    pub id: SourceId,
    /// The window's title (not sanitised); empty for a screen.
    pub title: String,
    /// The number Windows shows for a screen in its settings; 0 for a window.
    pub number: u32,
    /// Its size now.
    pub size: Size,
    /// Pictures a second a screen shows, when known.
    pub refresh: Option<u32>,
}

/// Why nothing (more) can be shared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ScreenProblem {
    /// This system cannot capture its screen this way.
    #[error("the system cannot capture its screen")]
    Unsupported,
    /// On Linux: GStreamer has no part that reads PipeWire.
    #[error("the part of GStreamer that reads PipeWire is missing")]
    NoPipeWirePart,
    /// The window was closed or the screen unplugged.
    #[error("the screen or window is gone")]
    Gone,
    /// The user closed the desktop's dialog without a choice.
    #[error("the user picked nothing")]
    Declined,
    /// The graphics card has no encoder for this, or it stopped working.
    #[error("the graphics card gives no video")]
    NoEncoder,
    /// The capture itself does not work.
    #[error("the screen could not be captured")]
    Failed,
}

/// How pictures are sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    /// The picture is made smaller until it has no more pixels than this, in
    /// its own shape. It is never made larger.
    pub max: Size,
    /// The most pictures a second.
    pub fps: u32,
    /// Bits a second.
    pub bitrate: u32,
}

/// The ways Windows gives a screen's pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Windows Graphics Capture; for screens Desktop Duplication when that
    /// does not start.
    Auto,
    /// Desktop Duplication: whole screens only, without the mouse pointer.
    Duplication,
}

/// What a share gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// H.264 made by the graphics card ([`Event::Encoded`]).
    Video,
    /// The pictures themselves ([`Event::Picture`]): works on every card, and
    /// also without one that makes video.
    Pictures,
}

/// What to share, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    /// What to capture.
    pub source: SourceId,
    /// How to send it.
    pub shape: Shape,
    /// What to give.
    pub output: Output,
    /// Show the mouse pointer.
    pub cursor: bool,
    /// How to capture.
    pub method: Method,
    /// Ask the graphics card to put this work before that of other apps.
    pub priority: bool,
}

/// What a share started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
    /// The graphics card's name.
    pub card: String,
    /// The encoder's name, for [`Output::Video`].
    pub encoder: Option<String>,
    /// The pictures come from Desktop Duplication.
    pub duplication: bool,
    /// The card was asked for a higher priority and did not refuse.
    pub priority: bool,
    /// The size of the source.
    pub source: Size,
    /// The size sent.
    pub size: Size,
}

/// A finished picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encoded {
    /// H.264 with 4-byte start codes; a keyframe begins with its headers.
    pub bytes: Vec<u8>,
    /// It can be shown without any picture before it.
    pub key: bool,
    /// Its size.
    pub size: Size,
    /// When the screen showed it.
    pub at: Instant,
    /// The screen had not changed: the last picture once more.
    pub repeat: bool,
    /// The time the encoder took.
    pub encoding: Duration,
    /// Pictures left out so far because the encoder was still busy.
    pub skipped: u64,
    /// Pictures the system gave so far, also those left out for the rate.
    pub captured: u64,
}

/// A picture that is not video yet.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Picture<'a> {
    /// What it shows.
    pub pixels: Pixels<'a>,
    /// The size to send it at. While a window changes its size this stays as
    /// it was, and the pixels go where [`Self::place`] says.
    pub size: Size,
    /// When the screen showed it.
    pub at: Instant,
    /// The screen had not changed: the last picture once more.
    pub repeat: bool,
}

impl Picture<'_> {
    /// Where the pixels go in a picture of [`Self::size`], with black around
    /// them: from the left, from the top, and how large. The first two are
    /// even.
    #[must_use]
    pub fn place(&self) -> (u32, u32, Size) {
        let Pixels::Bgra { size, .. } = self.pixels else {
            return (0, 0, self.size);
        };
        let [left, top, right, bottom] =
            rules::placed(size, self.size).map(|v| u32::try_from(v).unwrap_or(0));
        // One that is hundreds of times higher than wide still shows.
        let size = Size {
            width: right.saturating_sub(left).max(2),
            height: bottom.saturating_sub(top).max(2),
        };
        (left, top, size)
    }
}

impl std::fmt::Debug for Picture<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never what is on the screen.
        f.debug_struct("Picture")
            .field("size", &self.size)
            .field("repeat", &self.repeat)
            .finish_non_exhaustive()
    }
}

/// The pixels of a [`Picture`], in rows of `stride` bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pixels<'a> {
    /// Scaled by the graphics card to [`Picture::size`], in the colours video
    /// has (BT.601, limited range).
    Nv12 {
        /// The brightness, a byte each.
        y: &'a [u8],
        /// The colours, two bytes for every four pixels.
        uv: &'a [u8],
        /// Bytes from one row to the next, in both.
        stride: usize,
    },
    /// As the screen shows it, where the card does not scale: blue, green,
    /// red and a byte without meaning.
    Bgra {
        /// The pixels.
        bgra: &'a [u8],
        /// Bytes from one row to the next.
        stride: usize,
        /// The size they have.
        size: Size,
    },
}

/// What a [`Share`] tells.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event<'a> {
    /// The user picked something in the desktop's own dialog
    /// ([`SourceId::Portal`]).
    Picked {
        /// It is a window, which gives nothing while it is minimised.
        window: bool,
    },
    /// The capture and the encoder run, also after they were made again.
    Started(Started),
    /// The next picture, as video.
    Encoded(Encoded),
    /// The next picture, as it is.
    Picture(Picture<'a>),
    /// The share is over; the last event.
    Ended(ScreenProblem),
}

/// Tells the desktop which app asks to share: `id` is the name of its desktop
/// file. Only Wayland desktops show it, in their dialog.
pub fn name_app(id: &str) {
    #[cfg(target_os = "linux")]
    os::name_app(id);
    #[cfg(not(target_os = "linux"))]
    let _ = id;
}

/// Where the desktop's own dialog picks what is shared (Wayland), the source
/// that opens it, another one each time; `None` where [`sources`] lists them.
pub fn desktop_picks() -> Option<SourceId> {
    os::desktop_picks()
}

/// The screens, then the windows from front to back, without this app's own;
/// none where the desktop picks. Blocks while the system is asked.
pub fn sources() -> Result<Vec<Source>, ScreenProblem> {
    os::sources()
}

/// Whether any of this app's `window` is on the screen `monitor`
/// ([`SourceId::Screen`]); no where the system does not say. Blocks while it
/// is asked.
pub fn window_is_on(window: NativeWindow, monitor: u64) -> bool {
    os::window_is_on(window, monitor)
}

/// A small picture of a source, for the user to pick from.
#[derive(Clone, PartialEq, Eq)]
pub struct Preview {
    /// Its size.
    pub size: Size,
    /// Blue, green, red and 255 for each pixel, without gaps.
    pub bgra: Vec<u8>,
}

impl std::fmt::Debug for Preview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never what is on the screen.
        f.debug_struct("Preview")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// Hands a picture of each of `sources` that gives one to `each`, with its
/// place in the list, as they come. It covers `at_least` and is less than
/// twice as large, unless the source is smaller. A minimised window has none.
/// `each` says whether to go on, and so does `wanted` between two pictures.
///
/// Blocks: a few hundred milliseconds for a screen full of windows.
///
/// # Errors
///
/// When this system gives no pictures at all.
pub fn previews(
    sources: &[SourceId],
    at_least: Size,
    each: &mut dyn FnMut(usize, Preview) -> bool,
    wanted: &dyn Fn() -> bool,
) -> Result<(), ScreenProblem> {
    os::previews(sources, at_least, each, wanted)
}

/// Whether the user sees that small pictures are taken: before Windows 11 a
/// yellow frame shows around each source meanwhile.
pub fn previews_show() -> bool {
    os::previews_show()
}

/// Where a share's thread tells what happens.
type Sink = Box<dyn FnMut(Event<'_>) + Send>;

/// What the owner of a share and its thread both hold.
#[cfg_attr(
    not(any(windows, target_os = "linux")),
    expect(dead_code, reason = "no backend here")
)]
struct Link {
    /// Counts the thread's rounds in milliseconds since `made`.
    alive: AtomicU64,
    made: Instant,
    bell: Bell,
    wishes: std::sync::Mutex<Wishes>,
}

/// What the owner wants, newest only.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Wishes {
    stop: bool,
    shape: Option<Shape>,
    cursor: Option<bool>,
    key: bool,
    rest: bool,
}

#[cfg_attr(
    not(any(windows, target_os = "linux")),
    expect(dead_code, reason = "no backend here")
)]
impl Link {
    fn new() -> Self {
        Self {
            alive: AtomicU64::new(0),
            made: Instant::now(),
            bell: Bell::default(),
            wishes: std::sync::Mutex::default(),
        }
    }

    fn wish(&self, set: impl FnOnce(&mut Wishes)) {
        set(&mut lock(&self.wishes));
        self.bell.ring();
    }

    /// The wishes now; a change and an asked keyframe are given once.
    fn take(&self) -> Wishes {
        let mut wishes = lock(&self.wishes);
        let now = *wishes;
        wishes.shape = None;
        wishes.cursor = None;
        wishes.key = false;
        now
    }

    fn stopped(&self) -> bool {
        lock(&self.wishes).stop
    }

    fn alive(&self) {
        let now = u64::try_from(self.made.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.alive.store(now, Ordering::Relaxed);
    }
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Wakes the share's thread.
#[derive(Default)]
struct Bell {
    rung: std::sync::Mutex<bool>,
    wake: std::sync::Condvar,
}

/// Work that the share's thread waits for rings its bell.
#[cfg(target_os = "linux")]
impl std::task::Wake for Link {
    fn wake(self: Arc<Self>) {
        self.bell.ring();
    }
}

impl Bell {
    fn ring(&self) {
        *lock(&self.rung) = true;
        self.wake.notify_one();
    }

    #[cfg_attr(
        not(any(windows, target_os = "linux")),
        expect(dead_code, reason = "no backend here")
    )]
    fn wait(&self, most: Duration) {
        let (mut rung, _) = self
            .wake
            .wait_timeout_while(lock(&self.rung), most, |rung| !*rung)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *rung = false;
    }
}

/// A running capture. Dropping it ends the capture without waiting: a thread
/// that hangs in a graphics driver is left behind.
pub struct Share {
    link: Arc<Link>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for Share {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Share")
    }
}

impl Share {
    /// Starts capturing on a thread of its own, which calls `sink`. That must
    /// not block: the capture waits for it.
    pub fn start(
        request: Request,
        sink: impl FnMut(Event<'_>) + Send + 'static,
    ) -> Result<Self, ScreenProblem> {
        let link = Arc::new(Link::new());
        let thread = os::spawn(request, Arc::clone(&link), Box::new(sink))?;
        Ok(Self {
            link,
            thread: Some(thread),
        })
    }

    /// Changes how pictures are sent, from the next one on. A new size or
    /// rate of pictures makes a new encoder, which starts with a keyframe.
    pub fn set_shape(&self, shape: Shape) {
        self.link.wish(|w| w.shape = Some(shape));
    }

    /// Shows the mouse pointer from now on, or no more. A desktop that asked
    /// what to share draws it as the share began: for another answer it would
    /// ask again.
    pub fn set_cursor(&self, cursor: bool) {
        self.link.wish(|w| w.cursor = Some(cursor));
    }

    /// Makes the next picture a keyframe, at once, also when the screen does
    /// not change. Plain pictures come at once too.
    pub fn keyframe(&self) {
        self.link.wish(|w| w.key = true);
    }

    /// While nobody watches only two pictures a second are made; afterwards
    /// the first one is a keyframe.
    pub fn rest(&self, rest: bool) {
        self.link.wish(|w| {
            w.key |= w.rest && !rest;
            w.rest = rest;
        });
    }

    /// How long the thread has given no sign of life. It wakes at least twice
    /// a second, so two seconds mean it hangs.
    #[must_use]
    pub fn silent_for(&self) -> Duration {
        let alive = Duration::from_millis(self.link.alive.load(Ordering::Relaxed));
        self.link.made.elapsed().saturating_sub(alive)
    }

    /// Ends the capture and waits `most` for its thread; `false` when that
    /// did not end in time.
    #[must_use]
    pub fn stop(mut self, most: Duration) -> bool {
        self.link.wish(|w| w.stop = true);
        let Some(thread) = self.thread.take() else {
            return true;
        };
        let until = Instant::now() + most;
        while !thread.is_finished() {
            if Instant::now() >= until {
                return false;
            }
            std::thread::park_timeout(Duration::from_millis(5));
        }
        thread.join().is_ok()
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        self.link.wish(|w| w.stop = true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wish_is_taken_once_and_a_rest_stays() {
        let link = Link::new();
        let shape = Shape {
            max: Size {
                width: 1280,
                height: 720,
            },
            fps: 30,
            bitrate: 1,
        };
        link.wish(|w| {
            w.shape = Some(shape);
            w.key = true;
            w.rest = true;
        });
        let first = link.take();
        assert_eq!(
            (first.shape, first.key, first.rest),
            (Some(shape), true, true)
        );
        let second = link.take();
        assert_eq!((second.shape, second.key, second.rest), (None, false, true));
    }

    #[test]
    fn a_ring_before_the_wait_is_not_lost() {
        let bell = Bell::default();
        bell.ring();
        let start = Instant::now();
        bell.wait(Duration::from_secs(20));
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    #[test]
    fn elsewhere_nothing_can_be_shared_yet() {
        assert_eq!(sources(), Err(ScreenProblem::Unsupported));
    }
}
