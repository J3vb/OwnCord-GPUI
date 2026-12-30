//! Playing a video (D-702). Its sound runs through the output callback of the
//! clips and says how far along the video is; a thread decodes the pictures a
//! little ahead of that and shows each when its time comes. When the pictures
//! cannot keep up, the sound goes on and pictures are left out.

mod clock;

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::Thread;
use std::time::{Duration, Instant};

use tokio::sync::Notify;

pub use self::clock::SilentClock;
use super::decoder::Decoder;
use super::sound::VideoSound;
use super::{Picture, REORDER, Units, Video, VideoError, VideoFile, picture};
use crate::clips::{AudioOut, AudioStream, Fill, Playhead, long};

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

/// The pictures that are ready, in the order they are shown.
struct Reel {
    queue: VecDeque<(i64, Picture)>,
    /// Nothing was shown since decoding started here.
    fresh: bool,
    shown: Instant,
    /// Where the video was when the thread last looked, in nanoseconds.
    at: i64,
}

/// What the app and the thread share.
struct Screen {
    head: Arc<Playhead>,
    reel: Mutex<Reel>,
    now: Mutex<Option<Picture>>,
    changed: Notify,
    /// The size the pictures are shown at, in pixels: the width in the high
    /// half.
    fit: AtomicU64,
    /// No picture is ready, and the thread reads the file for the next one.
    dry: AtomicBool,
    stop: AtomicBool,
    failed: AtomicBool,
}

impl Screen {
    fn reel(&self) -> MutexGuard<'_, Reel> {
        self.reel.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where the video is, in nanoseconds.
    fn at(&self) -> i64 {
        i64::try_from(self.head.position().as_nanos()).unwrap_or(i64::MAX)
    }

    /// Shows the last picture whose time has come at `at`; where there is
    /// none yet, the first one when it `stands_in`.
    fn turn(&self, at: i64, stands_in: impl FnOnce(&Reel) -> bool) {
        let mut reel = self.reel();
        let due = reel.queue.partition_point(|(time, _)| *time <= at);
        let mut last = reel.queue.drain(..due).next_back();
        if last.is_none() && reel.fresh && stands_in(&reel) {
            last = reel.queue.pop_front();
        }
        if let Some((_, picture)) = last {
            reel.fresh = false;
            reel.shown = Instant::now();
            drop(reel);
            self.show(picture);
        }
    }

    /// Shows what is ready while the file does not arrive. After the last
    /// picture the sound stands still, and after a jump: the thread starts
    /// over there.
    fn turn_while_waiting(&self) {
        let at = self.at();
        let near = |(time, _): &(i64, Picture)| time.saturating_add(LOST) >= at;
        let jumped = {
            let reel = self.reel();
            at.saturating_add(BACK) < reel.at || !reel.queue.back().is_none_or(near)
        };
        if !jumped {
            self.turn(at, |_| false);
        }
        let dry = jumped || self.reel().queue.is_empty();
        self.dry.store(dry, Ordering::Release);
    }

    fn show(&self, picture: Picture) {
        *self.now.lock().unwrap_or_else(PoisonError::into_inner) = Some(picture);
        self.changed.notify_one();
    }

    fn set_fit(&self, (width, height): (u32, u32)) {
        let both = u64::from(width) << 32 | u64::from(height);
        self.fit.store(both, Ordering::Relaxed);
    }

    #[expect(clippy::cast_possible_truncation, reason = "each half is a u32")]
    fn fit(&self) -> (u32, u32) {
        let both = self.fit.load(Ordering::Relaxed);
        ((both >> 32) as u32, both as u32)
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
                reel: Mutex::new(Reel {
                    queue: VecDeque::new(),
                    fresh: true,
                    shown: Instant::now(),
                    at: 0,
                }),
                now: Mutex::new(None),
                changed: Notify::new(),
                fit: AtomicU64::default(),
                dry: AtomicBool::new(true),
                stop: AtomicBool::new(false),
                failed: AtomicBool::new(false),
            });
            screen.set_fit(fit);
            let shared = Arc::clone(&screen);
            let read = Arc::clone(&file);
            let thread = std::thread::Builder::new()
                .name("oc-video".into())
                .spawn(move || {
                    let (me, shows) = (std::thread::current().id(), Arc::clone(&shared));
                    read.while_waiting(move || {
                        if std::thread::current().id() == me {
                            shows.turn_while_waiting();
                        }
                    });
                    drop(read);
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

    /// The size its pictures are shown at now, in pixels. While it is paused
    /// the one that shows is made again.
    pub fn set_fit(&self, fit: (u32, u32)) {
        if self.screen.fit() != fit {
            self.screen.set_fit(fit);
            self.wake();
        }
    }

    /// The picture to show now, when there is a new one.
    pub fn take_picture(&self) -> Option<Picture> {
        let now = self.screen.now.lock();
        now.unwrap_or_else(PoisonError::into_inner).take()
    }

    /// Something that resolves at the next picture, or when the video fails.
    pub fn changed(&self) -> impl Future<Output = ()> + Send + use<> {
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
    /// The time of the last packet decoded, or where decoding was to start.
    /// In a file that starts it earlier, the packets up to there are on the
    /// way.
    decoded: i64,
    over: bool,
    /// The size the pictures are made for.
    fit: (u32, u32),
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
            decoded: i64::MIN,
            over: false,
            fit: screen.fit(),
            bad: 0,
        })
    }

    fn run(mut self) -> Result<(), VideoError> {
        while !self.screen.stop.load(Ordering::Acquire) {
            let at = self.screen.at();
            if self.is_elsewhere(at) {
                self.jump(at)?;
            }
            self.screen.reel().at = at;
            self.refit(at)?;
            let over = self.over;
            (self.screen).turn(at, |reel| reel.queue.len() >= AHEAD || over);
            if self.screen.reel().queue.len() < AHEAD && !self.over {
                match self.decode(at) {
                    // The app stopped it.
                    Err(VideoError::Stopped) => return Ok(()),
                    done => done?,
                }
                continue;
            }
            let playing = self.screen.head.is_playing();
            let next = self.screen.reel().queue.front().map(|(time, _)| *time);
            let left = next.map_or(i64::MAX, |time| time - at);
            let left = Duration::from_nanos(u64::try_from(left).unwrap_or(0));
            let most = if playing { NAP } else { REST };
            std::thread::park_timeout(if playing { left.min(most) } else { most });
        }
        Ok(())
    }

    /// Whether what is decoded next is not what is needed at `at`.
    fn is_elsewhere(&self, at: i64) -> bool {
        if at.saturating_add(BACK) < self.screen.reel().at {
            return true;
        }
        self.decoded.saturating_add(LOST) < at
            && (self.video.start_near(at)).is_some_and(|start| start > self.decoded)
    }

    /// Takes over the size the pictures are shown at. Those to come have it;
    /// while no more come, the last one is made again.
    fn refit(&mut self, at: i64) -> Result<(), VideoError> {
        let fit = self.screen.fit();
        if std::mem::replace(&mut self.fit, fit) != fit && !self.screen.head.is_playing() {
            // An old one stays until the new one is there.
            let fresh = self.screen.reel().fresh;
            self.jump(at)?;
            let mut reel = self.screen.reel();
            reel.fresh = fresh;
            reel.shown = Instant::now();
        }
        Ok(())
    }

    fn jump(&mut self, at: i64) -> Result<(), VideoError> {
        self.screen.reel().queue.clear();
        self.screen.dry.store(true, Ordering::Release);
        self.units = self.video.pictures(at)?;
        self.decoder = Decoder::new(&self.video.codec)?;
        self.held = Held::default();
        self.decoded = self.video.start_near(at).unwrap_or(i64::MIN);
        self.over = false;
        self.screen.reel().fresh = true;
        Ok(())
    }

    fn decode(&mut self, at: i64) -> Result<(), VideoError> {
        let unit = self.units.next();
        self.screen.dry.store(false, Ordering::Release);
        let unit = match unit {
            Ok(Some(unit)) => unit,
            // What is damaged further on ends there.
            Ok(None) | Err(VideoError::Corrupt) => {
                self.over = true;
                (self.screen.reel().queue).extend(self.held.until(i64::MAX));
                return Ok(());
            }
            Err(why) => return Err(why),
        };
        let late = unit.time.saturating_add(LATE) < at;
        // The last one whose time has come is always shown: it stays.
        let lively = {
            let reel = self.screen.reel();
            !reel.fresh && reel.shown.elapsed() < SIGN_OF_LIFE
        };
        let skip = late && unit.next <= at && lively;
        let fit = self.fit;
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
        (self.screen.reel().queue).extend(self.held.until(unit.settled));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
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
}
