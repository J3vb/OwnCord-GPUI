//! The screens and windows of this computer, captured for the call.
//!
//! Sizes and rates follow the current client (J3vb/OwnCord
//! `Client/src/lib/voice/{videoPresets,videoShareModes,shareFps}.ts`,
//! AGPL-3.0).

use std::borrow::Cow;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::I420Buffer;
use owncord_platform::screen as system;
pub use owncord_platform::screen::{
    Event, Method, Output, Picture, Pixels, Request, ScreenProblem, Shape, Size, SourceId, Started,
    name_app,
};
use owncord_voice_api::{
    PictureSize, ScreenPreview, ScreenShare, ScreenShareProblem, ScreenSource, ShareMode,
    ShareQuality, ShareableScreen,
};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::outlets::{Outlets, PictureSink};
use crate::video::TrackFrames;

/// What a running capture tells; called on its thread.
pub type Tell = Box<dyn FnMut(Event<'_>) + Send>;

/// Where the pictures of screens come from.
pub trait Screens: Send + Sync + 'static {
    /// The source that opens the desktop's own dialog, where that one picks.
    fn desktop_picks(&self) -> Option<ScreenSource> {
        None
    }

    /// The screens, then the windows from front to back, without this app's
    /// own. Waits for the system.
    ///
    /// # Errors
    ///
    /// Why there is no list.
    fn list(&self) -> Result<Vec<ShareableScreen>, ScreenProblem>;

    /// Small pictures of `sources`, as
    /// [`VoiceEngine::screen_previews`](owncord_voice_api::VoiceEngine::screen_previews)
    /// gives them.
    ///
    /// # Errors
    ///
    /// When there are none at all.
    fn previews(
        &self,
        _sources: &[ScreenSource],
        _at_least: PictureSize,
        _each: &mut dyn FnMut(usize, ScreenPreview) -> bool,
        _wanted: &dyn Fn() -> bool,
    ) -> Result<(), ScreenProblem> {
        Err(ScreenProblem::Unsupported)
    }

    /// Whether the user sees on their screen that those are taken.
    fn previews_show(&self) -> bool {
        false
    }

    /// Starts a capture on a thread of its own; dropping what this gives
    /// ends it soon, without waiting.
    ///
    /// # Errors
    ///
    /// Why it did not start.
    fn start(&self, request: Request, tell: Tell) -> Result<Box<dyn RunningScreen>, ScreenProblem>;
}

/// A capture that runs.
pub trait RunningScreen: Send + Sync {
    /// Changes the size and rate from the next picture on.
    fn set_shape(&self, shape: Shape);
    /// Shows the mouse pointer from now on, or no more, where the system can
    /// still change that.
    fn set_cursor(&self, cursor: bool);
    /// How long its thread has given no sign of life.
    fn silent_for(&self) -> Duration;
}

/// The screens the operating system knows.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemScreens;

impl Screens for SystemScreens {
    fn desktop_picks(&self) -> Option<ScreenSource> {
        system::desktop_picks().map(source_of)
    }

    fn list(&self) -> Result<Vec<ShareableScreen>, ScreenProblem> {
        Ok(system::sources()?.into_iter().map(shareable).collect())
    }

    fn previews(
        &self,
        sources: &[ScreenSource],
        at_least: PictureSize,
        each: &mut dyn FnMut(usize, ScreenPreview) -> bool,
        wanted: &dyn Fn() -> bool,
    ) -> Result<(), ScreenProblem> {
        // One this crate has no name for leaves its place empty.
        let (places, ids): (Vec<_>, Vec<_>) = sources
            .iter()
            .enumerate()
            .filter_map(|(place, source)| Some((place, source_id(*source)?)))
            .unzip();
        let at_least = Size {
            width: at_least.width,
            height: at_least.height,
        };
        let mut each = |index: usize, preview: system::Preview| {
            let size = PictureSize {
                width: preview.size.width,
                height: preview.size.height,
            };
            let preview = ScreenPreview {
                size,
                bgra: preview.bgra,
            };
            places.get(index).is_none_or(|place| each(*place, preview))
        };
        system::previews(&ids, at_least, &mut each, wanted)
    }

    fn previews_show(&self) -> bool {
        system::previews_show()
    }

    fn start(&self, request: Request, tell: Tell) -> Result<Box<dyn RunningScreen>, ScreenProblem> {
        let share = system::Share::start(request, tell)?;
        Ok(Box::new(share))
    }
}

impl RunningScreen for system::Share {
    fn set_shape(&self, shape: Shape) {
        Self::set_shape(self, shape);
    }

    fn set_cursor(&self, cursor: bool) {
        Self::set_cursor(self, cursor);
    }

    fn silent_for(&self) -> Duration {
        Self::silent_for(self)
    }
}

fn source_of(id: SourceId) -> ScreenSource {
    match id {
        SourceId::Screen { monitor } => ScreenSource::Screen { monitor },
        SourceId::Window { window, process } => ScreenSource::Window { window, process },
        SourceId::Portal { ask } => ScreenSource::Desktop { ask },
    }
}

fn shareable(source: system::Source) -> ShareableScreen {
    ShareableScreen {
        source: source_of(source.id),
        title: source.title.into(),
        number: source.number,
        size: PictureSize {
            width: source.size.width,
            height: source.size.height,
        },
        refresh: source.refresh,
    }
}

/// A user's words for `problem`.
pub(crate) fn problem(problem: ScreenProblem) -> ScreenShareProblem {
    match problem {
        ScreenProblem::Unsupported => ScreenShareProblem::Unsupported,
        ScreenProblem::Gone => ScreenShareProblem::Gone,
        ScreenProblem::Declined => ScreenShareProblem::Declined,
        _ => ScreenShareProblem::Failed,
    }
}

/// The most pictures a second a share is sent with.
const MOST_FPS: u32 = 60;

/// The box a share fits in.
fn largest(quality: ShareQuality) -> Size {
    let (width, height) = match quality {
        ShareQuality::Low | ShareQuality::Medium => (1280, 720),
        ShareQuality::High => (1920, 1080),
        ShareQuality::Source => (u32::MAX, u32::MAX),
    };
    Size { width, height }
}

/// Pictures a second of a share that nobody sees.
const REST_FPS: u32 = 2;

/// Pictures a second: at 30, the quality's own rate.
pub(crate) fn rate(share: &ScreenShare) -> u32 {
    match share.fps.clamp(1, MOST_FPS) {
        30 if share.quality == ShareQuality::Low && share.mode == ShareMode::Detail => 5,
        fps => fps,
    }
}

/// The most a share is sent with, in bit/s.
pub(crate) fn bitrate(share: &ScreenShare) -> u64 {
    let (detail, motion, motion_60) = match share.quality {
        ShareQuality::Low => (1_000_000, 1_500_000, 2_250_000),
        ShareQuality::Medium => (1_800_000, 3_000_000, 4_500_000),
        ShareQuality::High => (3_000_000, 6_000_000, 9_000_000),
        ShareQuality::Source => (5_500_000, 10_000_000, 15_000_000),
    };
    match (share.mode, share.fps) {
        (ShareMode::Motion, 31..) => motion_60,
        (ShareMode::Detail, 31..) => detail * 27 / 20,
        (ShareMode::Motion, 16..) => motion,
        (ShareMode::Detail, 16..) => detail,
        (ShareMode::Motion, _) => motion * 3 / 4,
        (ShareMode::Detail, _) => detail * 3 / 4,
    }
}

fn shape(share: &ScreenShare) -> Shape {
    Shape {
        max: largest(share.quality),
        fps: rate(share),
        bitrate: u32::try_from(bitrate(share)).unwrap_or(u32::MAX),
    }
}

/// The source as the system names it; `None` for one that it cannot name.
fn source_id(source: ScreenSource) -> Option<SourceId> {
    match source {
        ScreenSource::Screen { monitor } => Some(SourceId::Screen { monitor }),
        ScreenSource::Window { window, process } => Some(SourceId::Window { window, process }),
        ScreenSource::Desktop { ask } => Some(SourceId::Portal { ask }),
        _ => None,
    }
}

/// What a share asks of the system; `None` for a source it cannot name.
fn request(share: &ScreenShare, rests: bool) -> Option<Request> {
    let mut shape = shape(share);
    if rests {
        shape.fps = shape.fps.min(REST_FPS);
    }
    Some(Request {
        source: source_id(share.source)?,
        shape,
        output: Output::Pictures,
        cursor: share.cursor,
        method: Method::Auto,
        priority: true,
    })
}

/// How a capture goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureState {
    /// No picture yet.
    Starting,
    /// Pictures of this size come.
    Running(PictureSize),
    /// It ended by itself.
    Ended(ScreenProblem),
}

/// How often a capture's thread is looked at.
const LOOK_EVERY: Duration = Duration::from_secs(2);

/// A thread silent for so long hangs in the graphics driver: it wakes twice
/// a second.
const HANGS_AFTER: Duration = Duration::from_secs(4);

/// A window that gave no picture for so long gives none before the user opens
/// it: it is minimised.
const SHOWS_WITHIN: Duration = Duration::from_secs(3);

/// A running capture of one source.
pub(crate) struct ScreenCapture {
    request: Option<Request>,
    state: Arc<Mutex<CaptureState>>,
    outlets: Arc<Outlets>,
    running: Option<Box<dyn RunningScreen>>,
    started: Instant,
    /// When its thread is looked at next.
    look: Instant,
    /// It was silent at the last look. One silent look can be the computer
    /// that just woke from sleep.
    silent: bool,
}

impl fmt::Debug for ScreenCapture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScreenCapture").finish_non_exhaustive()
    }
}

fn set(state: &Mutex<CaptureState>, to: CaptureState) -> bool {
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    let changed = *state != to && !matches!(*state, CaptureState::Ended(_));
    if changed {
        *state = to;
    }
    changed
}

impl ScreenCapture {
    /// Captures what `share` names, slowly when it `rests`; `changed` is
    /// notified when [`Self::state`] changes.
    pub(crate) fn start(
        from: &dyn Screens,
        share: &ScreenShare,
        rests: bool,
        changed: Arc<Notify>,
    ) -> Self {
        let state = Arc::new(Mutex::new(CaptureState::Starting));
        let outlets = Arc::<Outlets>::default();
        let request = request(share, rests);
        let started = request.map_or(Err(ScreenProblem::Unsupported), |request| {
            let (state, outlets) = (state.clone(), outlets.clone());
            from.start(
                request,
                Box::new(move |event| {
                    let news = match event {
                        Event::Picture(picture) if picture.size.width < 2 || picture.size.height < 2 => false,
                        Event::Picture(picture) => match i420(&picture) {
                            Some(buffer) => {
                                let news = set(&state, CaptureState::Running(size_of(&buffer)));
                                outlets.give(buffer);
                                news
                            }
                            None => {
                                tracing::warn!(target: "owncord_voice", "a picture of the screen makes no sense");
                                set(&state, CaptureState::Ended(ScreenProblem::Failed))
                            }
                        },
                        Event::Started(started) => {
                            tracing::info!(target: "owncord_voice", card = %started.card, duplication = started.duplication, "a screen is captured");
                            false
                        }
                        Event::Ended(problem) => set(&state, CaptureState::Ended(problem)),
                        _ => false,
                    };
                    if news {
                        changed.notify_one();
                    }
                }),
            )
        });
        let running = match started {
            Ok(running) => Some(running),
            Err(problem) => {
                set(&state, CaptureState::Ended(problem));
                None
            }
        };
        Self {
            request,
            state,
            outlets,
            running,
            started: Instant::now(),
            look: Instant::now() + LOOK_EVERY,
            silent: false,
        }
    }

    /// Goes on with `share`; `false` when that needs another capture.
    pub(crate) fn follow(&mut self, share: &ScreenShare, rests: bool) -> bool {
        let same = match (request(share, rests), self.request) {
            (Some(new), Some(old)) => {
                let changed = Request {
                    shape: new.shape,
                    cursor: new.cursor,
                    ..old
                };
                new == changed
            }
            (new, old) => new == old,
        };
        if same {
            self.reshape(share, rests);
        }
        same
    }

    /// Goes on with the size, rate and pointer of `share`, whatever that
    /// shares.
    pub(crate) fn reshape(&mut self, share: &ScreenShare, rests: bool) {
        let (Some(new), Some(old)) = (request(share, rests), &mut self.request) else {
            return;
        };
        if new.shape != old.shape {
            old.shape = new.shape;
            if let Some(running) = &self.running {
                running.set_shape(new.shape);
            }
        }
        if new.cursor != old.cursor {
            old.cursor = new.cursor;
            if let Some(running) = &self.running {
                running.set_cursor(new.cursor);
            }
        }
    }

    /// Nothing came of the question `next` was for: this one goes on, and is
    /// what is shared under that name.
    pub(crate) fn stay_for(&mut self, next: &Self) {
        if let (Some(request), Some(next)) = (&mut self.request, next.request) {
            *request = Request {
                shape: request.shape,
                cursor: request.cursor,
                ..next
            };
        }
    }

    /// When it counts as a window that shows nothing, unless a picture comes
    /// before. The desktop's own dialog may be open for longer.
    pub(crate) fn dark_at(&self) -> Option<Instant> {
        let window = |r: &Request| matches!(r.source, SourceId::Window { .. });
        let waits =
            self.request.as_ref().is_some_and(window) && self.state() == CaptureState::Starting;
        waits.then(|| self.started + SHOWS_WITHIN)
    }

    pub(crate) fn state(&self) -> CaptureState {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Looks whether the capture's thread hangs, when that is due.
    pub(crate) fn look(&mut self, now: Instant) {
        if now < self.look {
            return;
        }
        self.look = now + LOOK_EVERY;
        let silent = self
            .running
            .as_ref()
            .is_some_and(|r| r.silent_for() >= HANGS_AFTER);
        if silent && self.silent {
            tracing::warn!(target: "owncord_voice", "the screen capture hangs");
            set(&self.state, CaptureState::Ended(ScreenProblem::Failed));
        }
        self.silent = silent;
    }

    /// When [`Self::look`] is due.
    pub(crate) fn deadline(&self) -> Instant {
        self.look
    }

    /// Sends the pictures to `sink` from now on, or nowhere.
    pub(crate) fn send_to(&self, sink: Option<Arc<dyn PictureSink>>) {
        self.outlets.send_to(sink);
    }

    /// Black goes out, unless this capture gave a picture already.
    pub(crate) fn blank(&self, size: PictureSize) {
        if self.state() == CaptureState::Starting {
            self.outlets.give(black(size.width, size.height));
        }
    }

    /// The pictures go nowhere, until they are sent or shown again.
    pub(crate) fn hide(&self) {
        self.outlets.clear();
    }

    /// Sends only a few pictures from now on, or all of them.
    pub(crate) fn rest(&self, rests: bool) {
        self.outlets.rest(rests);
    }

    /// Shows the pictures on these tracks from now on.
    pub(crate) fn show_on(&self, tracks: Vec<TrackFrames>) {
        self.outlets.show_on(tracks);
    }
}

impl Drop for ScreenCapture {
    /// The capture's thread may give a little more; it goes nowhere.
    fn drop(&mut self) {
        self.hide();
    }
}

fn size_of(buffer: &I420Buffer) -> PictureSize {
    let buffer: &dyn livekit::webrtc::prelude::VideoBuffer = buffer;
    PictureSize {
        width: buffer.width(),
        height: buffer.height(),
    }
}

fn black(width: u32, height: u32) -> I420Buffer {
    let mut black = I420Buffer::new(width, height);
    let (y, u, v) = black.data_mut();
    y.fill(16);
    u.fill(128);
    v.fill(128);
    black
}

/// `part` in a black picture of `size`, so far from its left and top edge.
/// Both are even, as colour has half the resolution.
fn framed(part: &I420Buffer, (left, top): (u32, u32), size: Size) -> I420Buffer {
    let mut out = black(size.width, size.height);
    let (from, to, width) = (part.strides(), out.strides(), size_of(part).width);
    let (y, u, v) = part.data();
    let (y_out, u_out, v_out) = out.data_mut();
    let half = ((left / 2, top / 2), width.div_ceil(2));
    lay((y, from.0), (y_out, to.0), (left, top), width);
    lay((u, from.1), (u_out, to.1), half.0, half.1);
    lay((v, from.2), (v_out, to.2), half.0, half.1);
    out
}

/// Copies the rows of a plane, each with its bytes from row to row, into
/// another one.
fn lay(from: (&[u8], u32), to: (&mut [u8], u32), (left, top): (u32, u32), width: u32) {
    let (left, width) = (left as usize, width as usize);
    let below = (to.0.chunks_mut(to.1 as usize)).skip(top as usize);
    for (to, from) in below.zip(from.0.chunks(from.1 as usize)) {
        if let (Some(to), Some(from)) = (to.get_mut(left..left + width), from.get(..width)) {
            to.copy_from_slice(from);
        }
    }
}

/// `plane` with `rows` rows of `row` bytes, `stride` apart, all whole: the
/// conversions below want the last one to have its padding too, which a card
/// leaves out (G-654). `None` when a row is missing.
fn whole(plane: &[u8], stride: usize, row: u32, rows: u32) -> Option<Cow<'_, [u8]>> {
    let (row, before) = (row as usize, (rows as usize).checked_sub(1)?);
    let start = stride.checked_mul(before)?;
    let end = start.checked_add(stride)?;
    if row > stride || plane.len() < start.checked_add(row)? {
        return None;
    }
    if plane.len() >= end {
        return Some(Cow::Borrowed(plane));
    }
    let mut padded = Vec::with_capacity(end);
    padded.extend_from_slice(plane);
    padded.resize(end, 0);
    Some(Cow::Owned(padded))
}

/// The picture as a frame of its own, at the size to send.
fn i420(picture: &Picture<'_>) -> Option<I420Buffer> {
    match picture.pixels {
        Pixels::Nv12 { y, uv, stride } => nv12(y, uv, stride, picture.size),
        Pixels::Bgra { bgra, stride, size } => {
            let even = Size {
                width: size.width & !1,
                height: size.height & !1,
            };
            let (row, w, h) = (
                even.width.checked_mul(4)?,
                i32::try_from(even.width).ok()?,
                i32::try_from(even.height).ok()?,
            );
            if w == 0 || h == 0 {
                return None;
            }
            let bgra = whole(bgra, stride, row, even.height)?;
            let from = u32::try_from(stride).ok()?;
            let mut whole = I420Buffer::new(even.width, even.height);
            let (y_to, u_to, v_to) = whole.strides();
            let (y, u, v) = whole.data_mut();
            yuv_helper::argb_to_i420(&bgra, from, y, y_to, u, u_to, v, v_to, w, h);
            let (left, top, part) = picture.place();
            if part != even {
                let (w, h) = (i32::try_from(part.width), i32::try_from(part.height));
                whole = whole.scale(w.ok()?, h.ok()?);
            }
            if part == picture.size {
                return Some(whole);
            }
            Some(framed(&whole, (left, top), picture.size))
        }
    }
}

fn nv12(y: &[u8], uv: &[u8], stride: usize, size: Size) -> Option<I420Buffer> {
    let Size { width, height } = size;
    let halves = height.div_ceil(2);
    let (w, h) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
    if w == 0 || h == 0 {
        return None;
    }
    let y = whole(y, stride, width, height)?;
    let uv = whole(uv, stride, width.next_multiple_of(2), halves)?;
    let from = u32::try_from(stride).ok()?;
    let mut out = I420Buffer::new(width, height);
    let (y_to, u_to, v_to) = out.strides();
    let (y_out, u_out, v_out) = out.data_mut();
    yuv_helper::nv12_to_i420(
        &y, from, &uv, from, y_out, y_to, u_out, u_to, v_out, v_to, w, h,
    );
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share(quality: ShareQuality, mode: ShareMode, fps: u32) -> ScreenShare {
        ScreenShare {
            source: ScreenSource::Screen { monitor: 1 },
            quality,
            mode,
            fps,
            cursor: true,
            copy: false,
        }
    }

    #[test]
    fn a_share_is_sent_at_the_rates_of_the_current_client() {
        use ShareMode::{Detail, Motion};
        use ShareQuality::{High, Low, Medium, Source};
        for (quality, mode, fps, want) in [
            (High, Detail, 30, (30, 3_000_000)),
            (High, Detail, 15, (15, 2_250_000)),
            (High, Detail, 60, (60, 4_050_000)),
            (Low, Detail, 30, (5, 1_000_000)),
            (Low, Motion, 30, (30, 1_500_000)),
            (Medium, Motion, 60, (60, 4_500_000)),
            (Medium, Motion, 15, (15, 2_250_000)),
            (Source, Motion, 240, (60, 15_000_000)),
        ] {
            let share = share(quality, mode, fps);
            assert_eq!((rate(&share), bitrate(&share)), want, "{share:?}");
        }
    }

    fn taken(pixels: Pixels<'_>, width: u32, height: u32) -> Option<I420Buffer> {
        i420(&Picture {
            pixels,
            size: Size { width, height },
            at: std::time::Instant::now(),
            repeat: false,
        })
    }

    #[test]
    fn a_picture_scaled_by_the_card_is_taken_as_it_is() {
        // Rows of 6 bytes for a picture 4 wide.
        let y: Vec<u8> = (0..12).collect();
        // The card leaves out the padding of the last row.
        let uv = [100, 200, 101, 201];
        let out = taken(
            Pixels::Nv12 {
                y: &y,
                uv: &uv,
                stride: 6,
            },
            4,
            2,
        )
        .unwrap();
        let (y_to, ..) = out.strides();
        let (y_out, u, v) = out.data();
        assert_eq!(y_out[..4], [0, 1, 2, 3]);
        assert_eq!(y_out[y_to as usize..][..4], [6, 7, 8, 9]);
        assert_eq!((&u[..2], &v[..2]), (&[100, 101][..], &[200, 201][..]));
    }

    #[test]
    fn a_picture_as_the_screen_shows_it_gets_video_colours_and_its_size() {
        // Red, in rows of 6 pixels; the last one ends with the picture.
        for (width, height) in [(5, 5), (4, 4), (6, 4)] {
            let bgra = [0, 0, 255, 0].repeat(6 * (height as usize - 1) + width as usize);
            let pixels = Pixels::Bgra {
                bgra: &bgra,
                stride: 24,
                size: Size { width, height },
            };
            let out = taken(pixels, 2, 2).unwrap();
            assert_eq!(size_of(&out).width, 2);
            let (y, u, v) = out.data();
            // BT.601 in limited range.
            for (got, want) in [(y[0], 81), (u[0], 90), (v[0], 240)] {
                assert!(got.abs_diff(want) <= 2, "{got} is not {want}");
            }
        }
    }

    #[test]
    fn a_window_that_changes_its_shape_gets_black_beside_it() {
        // Red, twice as wide as high, in a video that is still a square.
        let bgra = [0, 0, 255, 0].repeat(16 * 8);
        let pixels = Pixels::Bgra {
            bgra: &bgra,
            stride: 64,
            size: Size {
                width: 16,
                height: 8,
            },
        };
        let out = taken(pixels, 8, 8).unwrap();
        assert_eq!((size_of(&out).width, size_of(&out).height), (8, 8));
        let (stride, half, _) = out.strides();
        let (y, u, v) = out.data();
        let red = |row: u32| {
            let (at, half) = ((row * stride + 4) as usize, (row / 2 * half + 2) as usize);
            y[at].abs_diff(81) <= 2 && u[half].abs_diff(90) <= 2 && v[half].abs_diff(240) <= 2
        };
        let rows: Vec<_> = (0..8).map(red).collect();
        let (no, yes) = ([false; 2], [true; 4]);
        assert_eq!(rows, [&no[..], &yes, &no].concat());
        assert_eq!((y[0], u[0], v[0]), (16, 128, 128));
    }

    #[test]
    fn a_picture_with_too_few_bytes_is_left_out() {
        let short = Pixels::Nv12 {
            y: &[0; 15],
            uv: &[0; 8],
            stride: 4,
        };
        assert!(taken(short, 4, 4).is_none());
        let narrow = Pixels::Nv12 {
            y: &[0; 64],
            uv: &[0; 64],
            stride: 2,
        };
        assert!(taken(narrow, 4, 4).is_none());
        let bgra = Pixels::Bgra {
            bgra: &[0; 63],
            stride: 16,
            size: Size {
                width: 4,
                height: 4,
            },
        };
        assert!(taken(bgra, 4, 4).is_none());
    }
}
