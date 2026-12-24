//! The share's thread: takes the newest picture when one is due, scales it,
//! gives it to the encoder and hands on what comes out. It starts again by
//! itself when the graphics card or the capture fails.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_UNSUPPORTED;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};

use super::capture::{BUFFERS, Capture, Grab};
use super::duplication::Duplication;
use super::encoder::{ENCODERS_APART, Encoder, Input, Want};
use super::gpu::{Gpu, Picture, Scaler, size_of_texture};
use super::own_picture::Preview;
use super::read::{About, Reader};
use super::{failed, hidden, monitor_of, noted};
use crate::com::Com;
use crate::media_foundation;
use crate::screen::pace::{Due, Pace};
use crate::screen::rules::{Hidden, LOOK, Sizes, Tries, reason};
use crate::screen::{
    Event, Link, Method, Output, Request, ScreenProblem, Shape, Sink, Size, SourceId, Started,
};

/// The longest sleep, so that the owner sees the thread is alive.
const NAP: Duration = Duration::from_millis(250);
/// A capture of a screen gives a picture at once; one that gives none for
/// this long does not work here.
const FIRST: Duration = Duration::from_secs(5);
/// Between a failure and the next try.
const BREATH: Duration = Duration::from_millis(500);
/// Between two looks at a picture the card copies.
const READ: Duration = Duration::from_millis(2);
/// Pictures a second asked of the system while nobody sees them.
const REST_FPS: u32 = 2;

pub(super) fn run(mut request: Request, link: &Arc<Link>, mut sink: Sink) {
    link.alive();
    let _com = Com::start();
    // Only the encoder needs it, and some editions of Windows lack it.
    let video = (request.output == Output::Video).then(media_foundation::Started::new);
    let _video = match video.transpose() {
        Ok(video) => video,
        Err(why) => {
            let problem = match why {
                media_foundation::NotStarted::Missing => ScreenProblem::NoEncoder,
                media_foundation::NotStarted::Com(e) => failed("COM")(e),
            };
            sink(Event::Ended(problem));
            return;
        }
    };
    // The thread does little, but a game must not keep it waiting.
    // SAFETY: the value stands for the thread that asks.
    let own = unsafe { GetCurrentThread() };
    // SAFETY: a plain call about this thread.
    let _ = unsafe { SetThreadPriority(own, THREAD_PRIORITY_HIGHEST) };
    let mut tries = Tries::default();
    let mut duplicated = false;
    while let Err(problem) = session(&mut request, link, &mut sink, &mut duplicated) {
        tracing::info!(target: "owncord_platform", %problem, "the screen share stopped");
        let over = matches!(problem, ScreenProblem::Unsupported | ScreenProblem::Gone);
        if over || !tries.again(problem, Instant::now()) {
            sink(Event::Ended(problem));
            return;
        }
        let until = Instant::now() + BREATH;
        while Instant::now() < until {
            link.alive();
            link.bell.wait(NAP);
            if link.stopped() {
                return;
            }
        }
    }
}

/// Captures until the owner ends it. `duplicated` says whether Desktop
/// Duplication worked, now or in a session before.
fn session(
    request: &mut Request,
    link: &Arc<Link>,
    sink: &mut Sink,
    duplicated: &mut bool,
) -> Result<(), ScreenProblem> {
    let monitor = monitor_of(request.source);
    if monitor.is_none() {
        return Err(ScreenProblem::Gone);
    }
    let (gpu, scales) = match Gpu::new(monitor, request.priority) {
        // Pictures do not need a card that knows video.
        Err(_) if request.output == Output::Pictures => (Gpu::without_video(monitor), false),
        gpu => (gpu, true),
    };
    let video = request.output == Output::Video;
    let gpu = gpu.map_err(|e| {
        let problem = match e.code() {
            // A card, or Windows' stand-in for one, that makes no video.
            DXGI_ERROR_UNSUPPORTED if video => ScreenProblem::NoEncoder,
            DXGI_ERROR_UNSUPPORTED => ScreenProblem::Unsupported,
            _ => ScreenProblem::Failed,
        };
        noted("graphics card", problem)(e)
    })?;
    let gpu = Arc::new(gpu);
    Session::new(request, &gpu, link, scales, duplicated)?
        .run(link, sink)
        // Everything fails once the driver was restarted: that is no reason
        // to give up on the window or the encoder.
        .map_err(|problem| match gpu.check() {
            Ok(()) => problem,
            Err(e) => failed("graphics card lost")(e),
        })
}

/// Notes a step that should only have started work, but waited.
fn slow(step: &'static str, start: Instant) {
    let took = start.elapsed();
    if took > Duration::from_millis(5) {
        tracing::debug!(target: "owncord_platform", ?took, "{step} waited");
    }
}

/// Where the pictures come from.
enum Pictures {
    Capture(Capture),
    Duplication(Duplication),
}

impl Pictures {
    fn start(
        request: &Request,
        gpu: &Arc<Gpu>,
        link: &Arc<Link>,
        duplicated: bool,
    ) -> Result<Self, ScreenProblem> {
        let screen = matches!(request.source, SourceId::Screen { .. });
        match (request.method, screen) {
            (Method::Duplication, false) => Err(ScreenProblem::Unsupported),
            (Method::Duplication, true) => Duplication::start(gpu, link).map(Self::Duplication),
            (Method::Auto, _) => match Capture::start(request, gpu, link, BUFFERS) {
                Ok(capture) => Ok(Self::Capture(capture)),
                Err(problem) if !screen || problem == ScreenProblem::Gone => Err(problem),
                Err(problem) => Duplication::start(gpu, link)
                    .map(Self::Duplication)
                    .map_err(|other| reason(problem, other, duplicated)),
            },
        }
    }

    fn newest(&mut self) -> Result<Option<Grab>, ScreenProblem> {
        match self {
            Self::Capture(capture) => capture.newest(),
            Self::Duplication(duplication) => duplication.newest(),
        }
    }

    fn size(&self) -> Size {
        match self {
            Self::Capture(capture) => capture.size(),
            Self::Duplication(duplication) => duplication.size(),
        }
    }
}

struct Session<'a> {
    request: &'a mut Request,
    gpu: &'a Arc<Gpu>,
    pictures: Pictures,
    pace: Pace,
    sizes: Sizes,
    /// The newest picture, and the same one scaled.
    held: Option<Grab>,
    scaled: Option<Rc<Picture>>,
    encoder: Option<Encoder>,
    reader: Option<Reader>,
    /// The card scales; else the pictures are given as the screen shows them.
    scales: bool,
    scaler: Option<Scaler>,
    /// The small pictures for the user beside video.
    preview: Preview,
    /// The size last told.
    told: Option<Size>,
    duplicated: &'a mut bool,
    /// Pictures a second asked of the system.
    asked: u32,
    skipped: u64,
    captured: u64,
    begun: Instant,
}

impl<'a> Session<'a> {
    fn new(
        request: &'a mut Request,
        gpu: &'a Arc<Gpu>,
        link: &Arc<Link>,
        scales: bool,
        duplicated: &'a mut bool,
    ) -> Result<Self, ScreenProblem> {
        let pictures = Pictures::start(request, gpu, link, *duplicated)?;
        *duplicated |= matches!(pictures, Pictures::Duplication(_));
        Ok(Self {
            pictures,
            duplicated,
            pace: Pace::new(request.shape.fps),
            asked: request.shape.fps,
            sizes: Sizes::new(request.shape.max),
            request,
            gpu,
            held: None,
            scaled: None,
            encoder: None,
            reader: None,
            scales,
            scaler: None,
            preview: Preview::default(),
            told: None,
            skipped: 0,
            captured: 0,
            begun: Instant::now(),
        })
    }

    fn run(&mut self, link: &Arc<Link>, sink: &mut Sink) -> Result<(), ScreenProblem> {
        let mut looked = Instant::now();
        let mut tray = Hidden::default();
        loop {
            link.alive();
            let wishes = link.take();
            if wishes.stop {
                return Ok(());
            }
            if let Some(shape) = wishes.shape {
                self.reshape(shape);
            }
            if let Some(cursor) = wishes.cursor {
                self.request.cursor = cursor;
                if let Pictures::Capture(capture) = &self.pictures {
                    capture.set_cursor(cursor);
                }
            }
            self.pace.set_rest(wishes.rest);
            self.preview
                .want(wishes.preview && self.request.output == Output::Video);
            self.capture_at(if wishes.rest && !wishes.preview {
                REST_FPS
            } else {
                self.request.shape.fps
            });
            if wishes.key {
                self.pace.key();
            }
            self.hand_on(sink)?;
            self.look(link)?;
            let now = Instant::now();
            let video = self.request.output == Output::Video;
            let room = self.encoder.as_ref().is_none_or(Encoder::room)
                && (video || self.reader.as_ref().is_none_or(Reader::room));
            match self.pace.due(now, room) {
                Due::Nothing => {}
                Due::Skipped => self.skipped += 1,
                Due::Picture { repeat, key } => self.make(repeat, key, now, link, sink)?,
            }
            if let Some(grab) = &self.held {
                self.preview.make(self.gpu, grab, &mut self.reader, now);
            }
            if looked.elapsed() > LOOK {
                looked = Instant::now();
                self.gpu.check().map_err(failed("graphics card lost"))?;
                if tray.gone(hidden(self.request.source), looked) {
                    return Err(ScreenProblem::Gone);
                }
            }
            // Nothing rings when a copy is done.
            let copying = self.reader.as_ref().is_some_and(Reader::busy);
            let now = Instant::now();
            let most = if copying {
                READ
            } else {
                self.preview.wait(now).min(NAP)
            };
            link.bell.wait(self.pace.wait(now).min(most));
        }
    }

    fn reshape(&mut self, shape: Shape) {
        let old = std::mem::replace(&mut self.request.shape, shape);
        self.sizes.set_max(shape.max);
        if shape.fps != old.fps {
            self.pace.set_fps(shape.fps);
        } else if shape.bitrate != old.bitrate
            && let Some(encoder) = &mut self.encoder
        {
            // One that cannot is made again (`outdated`).
            let _ = encoder.set_bitrate(shape.bitrate);
        }
    }

    /// Asks the system for `fps` pictures a second.
    fn capture_at(&mut self, fps: u32) {
        if self.asked != fps {
            self.asked = fps;
            if let Pictures::Capture(capture) = &self.pictures {
                capture.set_fps(fps);
            }
        }
    }

    /// Whether the encoder was made for something else than a picture of
    /// `size` now.
    fn outdated(&self, size: Size) -> bool {
        let Shape { fps, bitrate, .. } = self.request.shape;
        self.encoder.as_ref().is_none_or(|e| {
            (e.want.size, e.want.fps) != (size, fps)
                || (e.want.bitrate != bitrate && e.made.elapsed() >= ENCODERS_APART)
        })
    }

    /// Hands on what is finished.
    fn hand_on(&mut self, sink: &mut Sink) -> Result<(), ScreenProblem> {
        if let Some(reader) = &mut self.reader
            && let Err(error) = reader.finished(self.gpu, |p| sink(Event::Picture(p)))
        {
            if self.request.output == Output::Pictures {
                return Err(failed("reading a picture")(error));
            }
            self.reader = None;
            self.preview.give_up(&error);
        }
        let Some(encoder) = &mut self.encoder else {
            return Ok(());
        };
        let broken = noted("encoder", ScreenProblem::NoEncoder);
        while let Some(mut encoded) = encoder.finished().map_err(&broken)? {
            encoded.skipped = self.skipped;
            encoded.captured = self.captured;
            sink(Event::Encoded(encoded));
        }
        encoder.check(Instant::now()).map_err(broken)
    }

    /// Takes the newest picture.
    fn look(&mut self, link: &Arc<Link>) -> Result<(), ScreenProblem> {
        if let Some(grab) = self.pictures.newest()? {
            self.captured += grab.count;
            self.held = Some(grab);
            self.scaled = None;
            self.preview.fresh();
            self.pace.fresh();
        } else if self.held.is_none()
            && matches!(self.request.source, SourceId::Screen { .. })
            && self.begun.elapsed() > FIRST
        {
            if matches!(self.pictures, Pictures::Duplication(_)) {
                tracing::info!(target: "owncord_platform", "no pictures of the screen");
                return Err(ScreenProblem::Failed);
            }
            tracing::info!(target: "owncord_platform", "no pictures; trying desktop duplication");
            let other = Duplication::start(self.gpu, link).map_err(|_| ScreenProblem::Failed)?;
            self.pictures = Pictures::Duplication(other);
            *self.duplicated = true;
            self.begun = Instant::now();
        }
        Ok(())
    }

    fn make(
        &mut self,
        repeat: bool,
        key: bool,
        now: Instant,
        link: &Arc<Link>,
        sink: &mut Sink,
    ) -> Result<(), ScreenProblem> {
        let Some(grab) = &self.held else {
            return Ok(());
        };
        let size = self.sizes.of(grab.content, now);
        if !self.scales {
            let (texture, content) = (grab.texture.clone(), grab.content);
            return self.read(&texture, content, size, repeat, sink);
        }
        let (fps, bitrate) = (self.request.shape.fps, self.request.shape.bitrate);
        let picture = match self.scaled.take().filter(|_| self.scaled_fits(size)) {
            Some(picture) => picture,
            None => match self.scale(size, fps) {
                Ok(Some(picture)) => picture,
                Ok(None) => {
                    self.skipped += 1;
                    return Ok(());
                }
                Err(_) if self.gpu.check().is_ok() => {
                    // Its encoder has no use for a picture of another size.
                    if self.request.output == Output::Video {
                        return Err(ScreenProblem::NoEncoder);
                    }
                    tracing::info!(target: "owncord_platform", "the card does not scale");
                    self.scales = false;
                    self.pace.again(repeat, key);
                    return Ok(());
                }
                Err(problem) => return Err(problem),
            },
        };
        self.scaled = Some(Rc::clone(&picture));
        if self.request.output == Output::Pictures {
            return self.read(&picture.texture, size, size, repeat, sink);
        }
        if self.outdated(size) {
            // The old one goes first: some cards run only a few at a time.
            self.encoder = None;
            let want = Want { size, fps, bitrate };
            let encoder = Encoder::new(self.gpu, want, link)
                .map_err(noted("encoder", ScreenProblem::NoEncoder))?;
            sink(Event::Started(self.started(size, Some(&encoder))));
            self.encoder = Some(encoder);
        }
        let (Some(encoder), Some(grab)) = (&mut self.encoder, &self.held) else {
            return Ok(());
        };
        let start = Instant::now();
        let given = encoder
            .give(Input::Picture(picture), grab.at, repeat, key)
            .map_err(noted("encoder input", ScreenProblem::NoEncoder))?;
        slow("giving a picture to the encoder", start);
        if !given {
            self.pace.again(repeat, key);
        }
        Ok(())
    }

    fn started(&self, size: Size, encoder: Option<&Encoder>) -> Started {
        Started {
            card: self.gpu.name.clone(),
            encoder: encoder.map(|e| e.name.clone()),
            duplication: matches!(self.pictures, Pictures::Duplication(_)),
            priority: self.gpu.priority,
            source: self.pictures.size(),
            size,
        }
    }

    /// Starts reading the `content` part of `texture`, which is to be sent at
    /// `size`.
    fn read(
        &mut self,
        texture: &ID3D11Texture2D,
        content: Size,
        size: Size,
        repeat: bool,
        sink: &mut Sink,
    ) -> Result<(), ScreenProblem> {
        if self.told != Some(size) {
            self.told = Some(size);
            sink(Event::Started(self.started(size, None)));
        }
        // What is still copied in the old size is left out.
        let scaled = self.scales;
        let mut reader = match self.reader.take().filter(|r| r.fits(content, scaled)) {
            Some(reader) => reader,
            None => Reader::new(content, scaled),
        };
        let at = self.held.as_ref().map_or_else(Instant::now, |g| g.at);
        let about = About { size, at, repeat };
        let given = reader
            .give(self.gpu, texture, about)
            .map_err(failed("copying a picture"));
        self.reader = Some(reader);
        given
    }

    fn scaled_fits(&self, size: Size) -> bool {
        self.scaler.as_ref().is_some_and(|s| s.to == size)
    }

    fn scale(&mut self, size: Size, fps: u32) -> Result<Option<Rc<Picture>>, ScreenProblem> {
        let Some(grab) = &self.held else {
            return Ok(None);
        };
        let from = size_of_texture(&grab.texture);
        let mut scaler = match self.scaler.take().filter(|s| s.fits(from, size)) {
            Some(scaler) => scaler,
            None => Scaler::new(self.gpu, from, size, fps, self.request.output)
                .map_err(failed("scaler"))?,
        };
        let start = Instant::now();
        let picture = scaler
            .scale(self.gpu, &grab.texture, grab.content)
            .map_err(failed("scaling"));
        slow("scaling", start);
        self.scaler = Some(scaler);
        picture
    }
}
