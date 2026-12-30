//! Playing a video (D-702). Its sound runs through the output callback of the
//! clips and says how far along the video is; a thread decodes the pictures a
//! little ahead of that and shows each when its time comes. When the pictures
//! cannot keep up, the sound goes on and pictures are left out.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::Thread;
use std::time::{Duration, Instant};

use tokio::sync::Notify;

use super::decoder::Decoder;
use super::sound::VideoSound;
use super::{Picture, REORDER, Units, Video, VideoError, VideoFile, picture};
use crate::clips::{AudioOut, AudioStream, Fill, OUT_RATE, Playhead, long};

/// How many pictures wait for their time.
const AHEAD: usize = 4;

/// How long the thread sleeps at most while the video plays, and while not.
const NAP: Duration = Duration::from_millis(20);
const REST: Duration = Duration::from_millis(100);

/// How far behind the sound pictures may be before some are left out.
const LATE: i64 = 80_000_000;

/// How far behind before decoding starts again closer to the sound.
const LOST: i64 = 500_000_000;

/// While pictures are late, one is still shown this often.
const SIGN_OF_LIFE: Duration = Duration::from_millis(250);

/// How much earlier than the last place is a jump back.
const BACK: i64 = 50_000_000;

/// The most packets in a row that cannot be decoded.
const MAX_BAD: usize = 300;

/// Decoded pictures that wait until no earlier one can come, at most
/// [`REORDER`] of them: a file that wants more shows the first too early.
#[derive(Default)]
pub(super) struct Held(Vec<(i64, Picture)>);

impl Held {
    pub(super) fn add(&mut self, time: i64, picture: Picture) {
        let at = self.0.partition_point(|(other, _)| *other <= time);
        self.0.insert(at, (time, picture));
    }

    pub(super) fn take_first(&mut self) -> Option<Picture> {
        (!self.0.is_empty()).then(|| self.0.remove(0).1)
    }

    /// The first one, when nothing before `settled` is still to come.
    pub(super) fn first_until(&mut self, settled: i64) -> Option<Picture> {
        (self.ready(settled) > 0).then(|| self.take_first())?
    }

    fn ready(&self, settled: i64) -> usize {
        let ready = self.0.partition_point(|(time, _)| *time <= settled);
        ready.max(self.0.len().saturating_sub(REORDER))
    }

    fn until(&mut self, settled: i64) -> impl Iterator<Item = (i64, Picture)> + '_ {
        let ready = self.ready(settled);
        self.0.drain(..ready)
    }
}

/// What the app and the thread share.
struct Screen {
    head: Arc<Playhead>,
    now: Mutex<Option<Arc<Picture>>>,
    changed: Notify,
    /// The size the pictures are shown at, in pixels.
    fit: (u32, u32),
    /// No picture is ready, and the thread reads the file for the next one.
    dry: AtomicBool,
    stop: AtomicBool,
    failed: AtomicBool,
}

impl Screen {
    fn show(&self, picture: Picture) {
        *self.now.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(picture));
        self.changed.notify_one();
    }

    fn fail(&self) {
        self.failed.store(true, Ordering::Release);
        self.head.pause();
        self.changed.notify_one();
    }
}

/// A video that plays, or is paused. Dropping it ends its threads and its
/// loads.
pub struct Showing {
    file: Arc<VideoFile>,
    sound: Arc<VideoSound>,
    screen: Arc<Screen>,
    thread: Option<Thread>,
}

impl Showing {
    /// A video at its start, not playing yet, its pictures about as large as
    /// `fit` pixels. Blocks while the parts of the file it needs arrive.
    pub fn new(file: Arc<VideoFile>, fit: (u32, u32)) -> Result<Self, VideoError> {
        super::guarded(|| {
            let video = Arc::new(Video::read(Arc::clone(&file), true)?);
            let sound = Arc::new(VideoSound::open(&video)?);
            let head = Playhead::over(long::Source::frames(&*sound), long::Source::rate(&*sound));
            let screen = Arc::new(Screen {
                head: Arc::new(head),
                now: Mutex::new(None),
                changed: Notify::new(),
                fit,
                dry: AtomicBool::new(true),
                stop: AtomicBool::new(false),
                failed: AtomicBool::new(false),
            });
            let shared = Arc::clone(&screen);
            let thread = std::thread::Builder::new()
                .name("oc-video".into())
                .spawn(move || {
                    let work = AssertUnwindSafe(|| Projector::new(video, &shared)?.run());
                    if !matches!(catch_unwind(work), Ok(Ok(()))) {
                        shared.fail();
                    }
                })
                .map_err(|_| VideoError::Unsupported)?;
            Ok(Self {
                file,
                sound,
                screen,
                thread: Some(thread.thread().clone()),
            })
        })
    }

    /// Where it is, and what steers it.
    pub fn head(&self) -> &Arc<Playhead> {
        &self.screen.head
    }

    /// How long it plays.
    pub fn length(&self) -> Duration {
        self.sound.length()
    }

    /// Whether it has no sound this client plays.
    pub fn is_silent(&self) -> bool {
        self.sound.is_silent()
    }

    /// Starts its sound on `out`, or for a silent one a clock in its place:
    /// it moves only while this lives.
    pub fn start(&self, out: &dyn AudioOut) -> Box<dyn AudioStream> {
        let fill = self.fill();
        if self.is_silent() {
            Box::new(SilentClock::start(fill))
        } else {
            out.start(fill)
        }
    }

    /// The output callback for its sound, from where it is. The sound stands
    /// still while the pictures wait for the file.
    pub fn fill(&self) -> Fill {
        let mut fill = long::fill(Arc::clone(&self.sound) as _, Arc::clone(self.head()));
        let (file, screen) = (Arc::clone(&self.file), Arc::clone(&self.screen));
        Box::new(move |out, channels| {
            if screen.dry.load(Ordering::Acquire) && file.is_waiting() {
                out.fill(0.);
            } else {
                fill(out, channels);
            }
        })
    }

    /// Jumps to `fraction` (0 to 1) of it.
    pub fn seek_to(&self, fraction: f32) {
        self.head().seek_to(fraction);
        self.wake();
    }

    /// The picture to show now.
    pub fn picture(&self) -> Option<Arc<Picture>> {
        let now = self.screen.now.lock();
        now.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Something that resolves at the next picture, or when the video fails.
    pub fn changed(&self) -> impl Future<Output = ()> + Send + 'static {
        let screen = Arc::clone(&self.screen);
        async move { screen.changed.notified().await }
    }

    /// Whether it waits for more of its file.
    pub fn is_waiting(&self) -> bool {
        self.file.is_waiting()
    }

    /// Whether it cannot go on: its file stopped arriving or is damaged.
    pub fn failed(&self) -> bool {
        self.screen.failed.load(Ordering::Acquire)
    }

    fn wake(&self) {
        if let Some(thread) = &self.thread {
            thread.unpark();
        }
    }
}

impl Drop for Showing {
    fn drop(&mut self) {
        self.screen.stop.store(true, Ordering::Release);
        self.head().pause();
        self.file.stop(VideoError::Stopped);
        self.wake();
    }
}

impl std::fmt::Debug for Showing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Showing")
            .field("length", &self.length())
            .field("at", &self.head().position())
            .finish_non_exhaustive()
    }
}

/// The thread that decodes the pictures.
struct Projector<'a> {
    video: Arc<Video>,
    screen: &'a Screen,
    units: Units,
    decoder: Decoder,
    held: Held,
    /// Pictures in the order they are shown.
    queue: VecDeque<(i64, Picture)>,
    /// The time of the last packet decoded, or where decoding was to start.
    /// In a file that starts it earlier, the packets up to there are on the
    /// way.
    decoded: i64,
    /// Where the video was when last looked at.
    at: i64,
    over: bool,
    /// Nothing was shown since decoding started here.
    fresh: bool,
    shown: Instant,
    bad: usize,
}

impl<'a> Projector<'a> {
    fn new(video: Arc<Video>, screen: &'a Screen) -> Result<Self, VideoError> {
        let units = video.pictures(0)?;
        let decoder = Decoder::new(&video.codec)?;
        Ok(Self {
            video,
            screen,
            units,
            decoder,
            held: Held::default(),
            queue: VecDeque::new(),
            decoded: i64::MIN,
            at: 0,
            over: false,
            fresh: true,
            shown: Instant::now(),
            bad: 0,
        })
    }

    fn run(mut self) -> Result<(), VideoError> {
        while !self.screen.stop.load(Ordering::Acquire) {
            let at = self.screen.head.position().as_nanos();
            let at = i64::try_from(at).unwrap_or(i64::MAX);
            if self.is_elsewhere(at) {
                self.jump(at)?;
            }
            self.at = at;
            self.show(at);
            if self.queue.len() < AHEAD && !self.over {
                match self.decode(at) {
                    // The app stopped it.
                    Err(VideoError::Stopped) => return Ok(()),
                    done => done?,
                }
                continue;
            }
            let playing = self.screen.head.is_playing();
            let left = self.queue.front().map_or(i64::MAX, |(time, _)| time - at);
            let left = Duration::from_nanos(u64::try_from(left).unwrap_or(0));
            let most = if playing { NAP } else { REST };
            std::thread::park_timeout(if playing { left.min(most) } else { most });
        }
        Ok(())
    }

    /// Whether what is decoded next is not what is needed at `at`.
    fn is_elsewhere(&self, at: i64) -> bool {
        if at.saturating_add(BACK) < self.at {
            return true;
        }
        self.decoded.saturating_add(LOST) < at
            && (self.video.start_near(at)).is_some_and(|start| start > self.decoded)
    }

    fn jump(&mut self, at: i64) -> Result<(), VideoError> {
        self.queue.clear();
        self.screen.dry.store(true, Ordering::Release);
        self.units = self.video.pictures(at)?;
        self.decoder = Decoder::new(&self.video.codec)?;
        self.held = Held::default();
        self.decoded = self.video.start_near(at).unwrap_or(i64::MIN);
        self.over = false;
        self.fresh = true;
        Ok(())
    }

    /// Shows the last picture whose time has come.
    fn show(&mut self, at: i64) {
        let due = self.queue.partition_point(|(time, _)| *time <= at);
        let mut last = self.queue.drain(..due).next_back();
        // Where there is none yet, the first one stands in for it.
        let waits = self.queue.len() >= AHEAD || self.over;
        if last.is_none() && self.fresh && waits {
            last = self.queue.pop_front();
        }
        if let Some((_, picture)) = last {
            self.fresh = false;
            self.shown = Instant::now();
            self.screen.show(picture);
        }
    }

    fn decode(&mut self, at: i64) -> Result<(), VideoError> {
        (self.screen.dry).store(self.queue.is_empty(), Ordering::Release);
        let unit = self.units.next();
        self.screen.dry.store(false, Ordering::Release);
        let unit = match unit {
            Ok(Some(unit)) => unit,
            // What is damaged further on ends there.
            Ok(None) | Err(VideoError::Corrupt) => {
                self.over = true;
                self.queue.extend(self.held.until(i64::MAX));
                return Ok(());
            }
            Err(why) => return Err(why),
        };
        let late = unit.time.saturating_add(LATE) < at;
        // The last one whose time has come is always shown: it stays.
        let skip = late && unit.next <= at && !self.fresh && self.shown.elapsed() < SIGN_OF_LIFE;
        let fit = self.screen.fit;
        let mut painted = None;
        let done = self.decoder.decode(&unit.data, &mut |planes| {
            if !skip {
                painted = picture::paint(&planes, &self.video.shape, fit).ok();
            }
        });
        // A packet that cannot be decoded is left out, as players do.
        self.bad = if done.is_ok() { 0 } else { self.bad + 1 };
        if self.bad > MAX_BAD {
            return Err(VideoError::Corrupt);
        }
        self.decoded = self.decoded.max(unit.time);
        if let Some(picture) = painted {
            self.held.add(unit.time, picture);
        }
        self.queue.extend(self.held.until(unit.settled));
        Ok(())
    }
}

/// Runs an output callback by the clock, without a device: for a video
/// without sound.
#[derive(Debug)]
pub struct SilentClock(Arc<AtomicBool>);

impl SilentClock {
    /// Frames for each call of the callback: a hundredth of a second.
    const FRAMES: usize = OUT_RATE as usize / 100;

    /// How far behind it may be before it goes on from now: the computer
    /// slept.
    const BEHIND: Duration = Duration::from_secs(1);

    /// Starts calling `fill`.
    pub fn start(mut fill: Fill) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let work = move || {
            let mut out = [0.; Self::FRAMES * 2];
            let (mut began, mut done) = (Instant::now(), 0_u32);
            while !stopped.load(Ordering::Acquire) {
                let due = Duration::from_millis(10) * done;
                let ahead = due.saturating_sub(began.elapsed());
                if ahead > Duration::ZERO {
                    std::thread::park_timeout(ahead);
                    continue;
                }
                if began.elapsed() > due + Self::BEHIND {
                    (began, done) = (Instant::now(), 0);
                }
                fill(&mut out, 2);
                done = done.saturating_add(1);
            }
        };
        let thread = std::thread::Builder::new().name("oc-video-clock".into());
        if let Err(error) = thread.spawn(work) {
            tracing::warn!(target: "owncord_client", %error, "no clock for a video");
        }
        Self(stop)
    }
}

impl Drop for SilentClock {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

impl AudioStream for SilentClock {
    fn failed(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    /// Edge case: a file whose every picture is shown before the ones that
    /// were decoded.
    #[test]
    fn only_so_many_pictures_wait() {
        let picture = Picture {
            width: 1,
            height: 1,
            bgra: vec![0; 4],
        };
        let (mut held, mut other) = (Held::default(), Held::default());
        for time in (0..100).rev() {
            held.add(time, picture.clone());
            held.until(i64::MIN).for_each(drop);
            other.add(time, picture.clone());
            other.first_until(i64::MIN);
            assert!(held.0.len() <= REORDER && other.0.len() <= REORDER);
        }
        assert_eq!(held.until(i64::MAX).count(), REORDER);
    }

    /// Edge case: the computer sleeps while a video without sound plays.
    #[test]
    fn a_clock_that_slept_does_not_catch_up() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let began = Instant::now();
        let _clock = SilentClock::start(Box::new(move |_, _| {
            if counted.fetch_add(1, Ordering::Relaxed) == 0 {
                owncord_testutil::nap(Duration::from_millis(1500));
            }
        }));
        owncord_testutil::nap(Duration::from_millis(1700));
        // All of them a hundredth of a second apart, but for the sleep.
        let most = (began.elapsed().as_millis() - 1500) / 10 + 2;
        assert!(calls.load(Ordering::Relaxed) as u128 <= most);
    }
}
