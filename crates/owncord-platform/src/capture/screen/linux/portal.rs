//! Wayland: the desktop asks the user what to share
//! (`org.freedesktop.portal.ScreenCast`, with ashpd) and PipeWire gives its
//! pictures, read by GStreamer.

use std::future::poll_fn;
use std::os::fd::{AsRawFd as _, OwnedFd};
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{PersistMode, ResponseError, Session};
use futures_util::{FutureExt as _, Stream, StreamExt as _};
use gstreamer as gst;

use gstreamer::prelude::*;
use gstreamer_app::{AppSink, AppSinkCallbacks};
use gstreamer_video::{VideoCropMeta, VideoFrame, VideoFrameExt as _, VideoInfo};

use super::run::NAP;
use super::{Pictures, Shown, noted};
use crate::screen::{Link, ScreenProblem, Size, SourceId};

/// How long the desktop has for an answer that needs no user.
const ANSWER: Duration = Duration::from_secs(10);
/// How long GStreamer has to start: the first time it looks at every plugin.
const LOAD: Duration = Duration::from_secs(60);
/// How long the desktop has to end a session.
const GOODBYE: Duration = Duration::from_secs(1);
/// How long the pictures have to begin. The desktop sends the first one at
/// once.
const FIRST: Duration = Duration::from_secs(5);

static APP: OnceLock<String> = OnceLock::new();

/// The name of this app's desktop file, for the desktop's question.
pub(in crate::capture::screen) fn name_app(id: &str) {
    APP.get_or_init(|| id.to_owned());
}

/// What the user picks in the desktop's own dialog, which each new number
/// opens again.
pub(super) fn source() -> SourceId {
    static ASKED: AtomicU32 = AtomicU32::new(0);
    SourceId::Portal {
        ask: ASKED.fetch_add(1, Ordering::Relaxed),
    }
}

/// Whether the pictures could be read, before the user is asked.
fn readable() -> Result<(), ScreenProblem> {
    crate::gst::start().map_err(noted("GStreamer", ScreenProblem::Unsupported))?;
    parts(|name| gst::ElementFactory::find(name).is_some())
}

/// Whether GStreamer `has` every part that reads the pictures. The one for
/// PipeWire is a package of its own on every system, and often missing.
fn parts(has: impl Fn(&str) -> bool) -> Result<(), ScreenProblem> {
    let parts = ["pipewiresrc", "videoconvert", "capsfilter", "appsink"];
    let Some(name) = parts.into_iter().find(|name| !has(name)) else {
        return Ok(());
    };
    tracing::info!(target: "owncord_platform", name, "a part of GStreamer is missing");
    Err(match name {
        "pipewiresrc" => ScreenProblem::NoPipeWirePart,
        _ => ScreenProblem::Unsupported,
    })
}

/// [`readable`] on a thread of its own, as the first start can take long.
/// `None` when the owner ends the share meanwhile.
fn look(link: &Arc<Link>) -> Option<Result<(), ScreenProblem>> {
    let found = Arc::new(OnceLock::new());
    let (told, bell) = (Arc::clone(&found), Arc::clone(link));
    let looks = std::thread::Builder::new().name("screen-gst".into());
    let started = looks.spawn(move || {
        let _ = told.set(readable());
        bell.bell.ring();
    });
    if let Err(error) = started {
        return Some(Err(noted("a thread", ScreenProblem::Failed)(error)));
    }
    let ready = poll_fn(|_| found.get().map_or(Poll::Pending, |r| Poll::Ready(*r)));
    let ready = wait_for(ready, link, Some(LOAD));
    ready.or_else(|| (!link.stopped()).then_some(Err(ScreenProblem::Failed)))
}

/// Does `work` on the share's thread, which goes on showing that it lives.
/// `None` when the owner ends the share, or after `most`.
fn wait_for<T>(
    work: impl Future<Output = T>,
    link: &Arc<Link>,
    most: Option<Duration>,
) -> Option<T> {
    let waker = Waker::from(Arc::clone(link));
    let mut context = Context::from_waker(&waker);
    let mut work = pin!(work);
    let start = Instant::now();
    loop {
        link.alive();
        if link.stopped() || most.is_some_and(|most| start.elapsed() > most) {
            return None;
        }
        if let Poll::Ready(done) = work.as_mut().poll(&mut context) {
            return Some(done);
        }
        link.bell.wait(NAP);
    }
}

/// Tells that the desktop ended the share: the user pressed its stop button.
type Closed<'a> = Pin<Box<dyn Stream<Item = ()> + Send + 'a>>;

/// What the user picked, for as long as this lives.
pub(super) struct Picked {
    portal: Screencast,
    session: Session<Screencast>,
    /// The picked screen or window in PipeWire.
    node: u32,
    /// The desktop says that it is a window.
    pub(super) window: bool,
}

fn problem(error: &ashpd::Error) -> ScreenProblem {
    match error {
        ashpd::Error::Response(ResponseError::Cancelled) => ScreenProblem::Declined,
        ashpd::Error::PortalNotFound(_) | ashpd::Error::RequiresVersion(..) => {
            ScreenProblem::Unsupported
        }
        _ => ScreenProblem::Failed,
    }
}

fn refused(step: &'static str) -> impl Fn(ashpd::Error) -> ScreenProblem {
    move |error| noted(step, problem(&error))(error)
}

/// Asks the user what to share. `None` when the owner ended the share before
/// they answered.
pub(super) fn ask(cursor: bool, link: &Arc<Link>) -> Result<Option<Picked>, ScreenProblem> {
    let Some(found) = look(link) else {
        return Ok(None);
    };
    found?;
    let silent = |link: &Arc<Link>| {
        if link.stopped() {
            return Ok(None);
        }
        tracing::info!(target: "owncord_platform", "the desktop does not answer");
        Err(ScreenProblem::Failed)
    };
    let Some(ready) = wait_for(prepare(cursor), link, Some(ANSWER)) else {
        return silent(link);
    };
    let (portal, session) = ready?;
    // The user takes the time they want.
    let picked = wait_for(
        async {
            portal
                .start(&session, None, Default::default())
                .await?
                .response()
        },
        link,
        None,
    );
    let Some(picked) = picked else {
        close(&session);
        return Ok(None);
    };
    let picked = picked.map_err(refused("the desktop's question"))?;
    let stream = picked.streams().first().ok_or(ScreenProblem::Failed)?;
    let node = stream.pipe_wire_node_id();
    let window = stream.source_type() == Some(SourceType::Window);
    Ok(Some(Picked {
        portal,
        session,
        node,
        window,
    }))
}

async fn prepare(cursor: bool) -> Result<(Screencast, Session<Screencast>), ScreenProblem> {
    let bus = zbus::Connection::session()
        .await
        .map_err(noted("session bus", ScreenProblem::Unsupported))?;
    // An older desktop has no list of apps and finds the name another way.
    if let Some(id) = APP.get().and_then(|id| id.parse().ok())
        && let Err(error) = ashpd::register_host_app_with_connection(bus.clone(), id).await
    {
        tracing::info!(target: "owncord_platform", %error, "the app id was not registered");
    }
    let portal = Screencast::with_connection(bus)
        .await
        .map_err(refused("the screen cast portal"))?;
    let session = portal
        .create_session(Default::default())
        .await
        .map_err(refused("a session"))?;
    let kinds = portal.available_source_types().await;
    let kinds = kinds.map_err(refused("what can be shared"))?;
    // One that cannot leave the pointer out shows it.
    let modes = portal.available_cursor_modes().await.unwrap_or_default();
    let wanted = if cursor {
        CursorMode::Embedded
    } else {
        CursorMode::Hidden
    };
    let mut options = SelectSourcesOptions::default()
        .set_sources(kinds & (SourceType::Monitor | SourceType::Window))
        .set_multiple(false)
        .set_persist_mode(PersistMode::DoNot);
    if modes.contains(wanted) {
        options = options.set_cursor_mode(wanted);
    }
    portal
        .select_sources(&session, options)
        .await
        .and_then(|request| request.response())
        .map_err(refused("what may be picked"))?;
    Ok((portal, session))
}

/// The desktop's sign that something is shared goes away.
fn close(session: &Session<Screencast>) {
    let _ = wait_for(session.close(), &Arc::new(Link::new()), Some(GOODBYE));
}

impl Drop for Picked {
    fn drop(&mut self) {
        close(&self.session);
    }
}

impl Picked {
    /// At most `fps` pictures a second from now on, also again after a
    /// failure.
    pub(super) fn play(&self, fps: u32, link: &Arc<Link>) -> Result<Playing<'_>, ScreenProblem> {
        let closed = wait_for(self.session.receive_closed(), link, Some(ANSWER));
        let closed = closed.ok_or(ScreenProblem::Failed)?;
        let closed = closed.map_err(refused("the desktop's stop button"))?;
        Ok(Playing {
            pictures: self.pictures(fps, link)?,
            picked: self,
            closed: Box::pin(closed.map(|_| ())),
            link: Arc::clone(link),
        })
    }

    fn pictures(&self, fps: u32, link: &Arc<Link>) -> Result<Pipeline, ScreenProblem> {
        let remote = self
            .portal
            .open_pipe_wire_remote(&self.session, Default::default());
        let remote = wait_for(remote, link, Some(ANSWER)).ok_or(ScreenProblem::Failed)?;
        let remote = remote.map_err(refused("PipeWire"))?;
        let make = |name: &str| {
            (gst::ElementFactory::make(name).build())
                .map_err(noted("a part of GStreamer", ScreenProblem::Unsupported))
        };
        let source = make("pipewiresrc")?;
        source.set_property("fd", remote.as_raw_fd());
        source.set_property("path", self.node.to_string());
        // Older releases can give a picture whose memory PipeWire uses again.
        source.set_property("always-copy", true);
        source.set_property("do-timestamp", true);
        let mut pictures = Pipeline::play(&source, remote, fps, link)?;
        pictures.window = self.window;
        Ok(pictures)
    }
}

/// Pictures in normal memory, not on the graphics card, at most `fps` a
/// second: else the desktop makes one of every picture it shows, and reads
/// each back from the card. A screen that is slower than `fps` takes the
/// second kind.
fn kinds(fps: u32) -> gst::Caps {
    let most = i32::try_from(fps.clamp(1, 240)).unwrap_or(240);
    let slowed = gst::Structure::builder("video/x-raw")
        .field("max-framerate", gst::Fraction::new(most, 1))
        .build();
    gst::Caps::builder_full()
        .structure(slowed)
        .structure(gst::Structure::new_empty("video/x-raw"))
        .build()
}

/// `source ! raw video ! videoconvert ! BGRx ! appsink`
struct Pipeline {
    pipeline: gst::Pipeline,
    sink: AppSink,
    begun: Instant,
    newest: Option<gst::Sample>,
    shown: Option<Whole>,
    /// It is of a window.
    window: bool,
    /// Open for as long as the source reads from it.
    _remote: OwnedFd,
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// A picture, held for as long as it may be shown again.
struct Whole {
    frame: VideoFrame<gstreamer_video::video_frame::Readable>,
    /// Where the part that is shared begins, in bytes.
    start: usize,
    stride: usize,
    size: Size,
}

impl Whole {
    fn new(sample: &gst::Sample) -> Option<Self> {
        let info = VideoInfo::from_caps(sample.caps()?).ok()?;
        let buffer = sample.buffer_owned()?;
        // A window can be a part of a larger picture.
        let part = buffer.meta::<VideoCropMeta>().map(|m| m.rect());
        let (x, y, width, height) = part.unwrap_or((0, 0, info.width(), info.height()));
        let fits = x.checked_add(width)? <= info.width() && y.checked_add(height)? <= info.height();
        let frame = VideoFrame::from_buffer_readable(buffer, &info).ok()?;
        let stride = usize::try_from(*frame.plane_stride().first()?).ok()?;
        (fits && width > 0 && height > 0).then(|| Self {
            start: y as usize * stride + x as usize * 4,
            frame,
            stride,
            size: Size { width, height },
        })
    }
}

impl Pipeline {
    fn play(
        source: &gst::Element,
        remote: OwnedFd,
        fps: u32,
        link: &Arc<Link>,
    ) -> Result<Self, ScreenProblem> {
        let failed = |_| ScreenProblem::Failed;
        let make = |name: &str| {
            (gst::ElementFactory::make(name).build())
                .map_err(noted("a part of GStreamer", ScreenProblem::Unsupported))
        };
        let (wanted, convert, filter) = (
            make("capsfilter")?,
            make("videoconvert")?,
            make("capsfilter")?,
        );
        wanted.set_property("caps", kinds(fps));
        let bgrx = gst::Caps::builder("video/x-raw")
            .field("format", "BGRx")
            .build();
        filter.set_property("caps", bgrx);
        // Only the newest picture is of use.
        let sink = AppSink::builder()
            .max_buffers(1)
            .drop(true)
            .sync(false)
            .build();
        let bell = Arc::clone(link);
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |_| {
                    bell.bell.ring();
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        let pipeline = gst::Pipeline::new();
        let parts = [source, &wanted, &convert, &filter, sink.upcast_ref()];
        pipeline.add_many(parts).map_err(failed)?;
        gst::Element::link_many(parts).map_err(failed)?;
        let this = Self {
            pipeline,
            sink,
            begun: Instant::now(),
            newest: None,
            shown: None,
            window: false,
            _remote: remote,
        };
        this.pipeline
            .set_state(gst::State::Playing)
            .map_err(noted("GStreamer", ScreenProblem::Failed))?;
        Ok(this)
    }

    /// Whether the pictures ended.
    fn check(&self) -> Result<(), ScreenProblem> {
        let Some(bus) = self.pipeline.bus() else {
            return Ok(());
        };
        while let Some(message) = bus.pop() {
            match message.view() {
                gst::MessageView::Eos(_) => return Err(ScreenProblem::Gone),
                gst::MessageView::Error(e) => {
                    return Err(noted("pictures", ScreenProblem::Failed)(e.error()));
                }
                _ => {}
            }
        }
        let none = self.newest.is_none() && self.shown.is_none();
        if none && self.begun.elapsed() > FIRST && !self.minimised() {
            tracing::info!(target: "owncord_platform", "no pictures of the screen");
            return Err(ScreenProblem::Failed);
        }
        Ok(())
    }

    /// Whether a window that gives nothing is only minimised: the desktop
    /// and this app agreed on the form of its pictures.
    fn minimised(&self) -> bool {
        let pad = self.sink.static_pad("sink");
        self.window && pad.is_some_and(|p| p.current_caps().is_some())
    }

    fn changed(&mut self) -> Result<bool, ScreenProblem> {
        self.check()?;
        if let Some(sample) = self.sink.try_pull_sample(gst::ClockTime::ZERO) {
            self.newest = Some(sample);
        }
        Ok(self.newest.is_some())
    }

    fn take(&mut self) -> bool {
        let whole = self.newest.take().as_ref().and_then(Whole::new);
        let any = whole.is_some();
        if any {
            self.shown = whole;
        }
        any
    }

    /// Ends the pictures and gives the last one.
    fn last(&mut self) -> Option<Whole> {
        let _ = self.changed();
        self.take();
        let _ = self.pipeline.set_state(gst::State::Null);
        self.shown.take()
    }
}

/// The running pictures of a [`Picked`].
pub(super) struct Playing<'a> {
    pictures: Pipeline,
    picked: &'a Picked,
    closed: Closed<'a>,
    link: Arc<Link>,
}

impl Pictures for Playing<'_> {
    fn changed(&mut self) -> Result<bool, ScreenProblem> {
        if self.closed.next().now_or_never().is_some() {
            return Err(ScreenProblem::Gone);
        }
        self.pictures.changed()
    }

    fn take(&mut self) -> Result<bool, ScreenProblem> {
        Ok(self.pictures.take())
    }

    fn shown(&self) -> Option<Shown<'_>> {
        let whole = self.pictures.shown.as_ref()?;
        Some(Shown {
            bgra: whole.frame.plane_data(0).ok()?.get(whole.start..)?,
            stride: whole.stride,
            size: whole.size,
        })
    }

    /// The desktop hears of another rate with a new stream of what the user
    /// picked. The last picture stays until that one gives something, which
    /// can take long: a window may be minimised.
    fn set_fps(&mut self, fps: u32) -> Result<(), ScreenProblem> {
        let last = self.pictures.last();
        self.pictures = self.picked.pictures(fps, &self.link)?;
        self.pictures.shown = last;
        Ok(())
    }

    fn patience(&self) -> Duration {
        NAP
    }

    fn from(&self) -> &'static str {
        "PipeWire"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only one of them can be helped with a package.
    #[test]
    fn a_missing_part_and_a_missing_portal_are_told_apart() {
        assert_eq!(parts(|_| true), Ok(()));
        let without = |part: &'static str| parts(move |name| name != part);
        assert_eq!(without("pipewiresrc"), Err(ScreenProblem::NoPipeWirePart));
        assert_eq!(without("videoconvert"), Err(ScreenProblem::Unsupported));
        let name = "org.freedesktop.portal.ScreenCast".try_into().unwrap();
        let no_portal = ashpd::Error::PortalNotFound(name);
        assert_eq!(problem(&no_portal), ScreenProblem::Unsupported);
    }
}
