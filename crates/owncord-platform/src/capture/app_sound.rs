//! The sound other apps play (architecture section 9.7): the apps that can
//! be shared as music, and a [`Capture`] of one app's sound, of a window's
//! app, or of everything except this app.
//!
//! After J3vb/OwnCord `Client/src-tauri/src/windows_app_audio/` and
//! `Client/src-tauri/src/native_voice/share_audio.rs` (AGPL-3.0): Windows'
//! own process loopback, and the PulseAudio protocol, which PipeWire speaks
//! too.

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

#[cfg(any(windows, test))]
mod again;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(any(windows, target_os = "linux")))]
mod other;
#[cfg(any(windows, test))]
mod rules;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as os;
#[cfg(not(any(windows, target_os = "linux")))]
use other as os;
#[cfg(windows)]
use windows as os;

/// Samples a second, for each channel.
pub const RATE: u32 = 48_000;
/// Samples in a [`Block`]: 10 ms, left and right in turn.
pub const BLOCK: usize = RATE as usize / 100 * 2;
/// 10 ms of sound.
pub type Block = [i16; BLOCK];

/// An app from [`apps`], while it runs.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AppId {
    /// The first process of the app (Windows); 0 on Linux, where a sandboxed
    /// app gives a number that means nothing here.
    process: u32,
    /// The file it runs (Windows), or what it calls itself (Linux).
    program: String,
}

impl AppId {
    /// The id made of what [`Self::parts`] gave.
    #[must_use]
    pub fn new(process: u32, program: impl Into<String>) -> Self {
        Self {
            process,
            program: program.into(),
        }
    }

    /// What it is made of, to carry it over a boundary. The numbers and the
    /// text mean nothing elsewhere.
    #[must_use]
    pub fn parts(&self) -> (u32, &str) {
        (self.process, &self.program)
    }
}

/// A small picture, 4 bytes a pixel: red, green, blue, alpha.
#[derive(Clone, PartialEq, Eq)]
pub struct Icon {
    /// Pixels from left to right.
    pub width: u32,
    /// Pixels from top to bottom.
    pub height: u32,
    /// The rows from top to bottom.
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Icon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Icon({}x{})", self.width, self.height)
    }
}

/// An app that has the sound output open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    /// What [`Target::App`] takes.
    pub id: AppId,
    /// Its name (not sanitised).
    pub name: String,
    /// Its icon, where the system gives one.
    pub icon: Option<Icon>,
    /// It plays now.
    pub playing: bool,
}

/// Whose sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Every app's except this one, so a call does not hear itself.
    Everything,
    /// The app a window belongs to.
    Window {
        /// The window's handle (Windows); not read on Linux.
        window: u64,
        /// The process that owns it.
        process: u32,
    },
    /// An app from [`apps`].
    App(AppId),
}

/// Why there is no (more) sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SoundProblem {
    /// This system cannot give one app's sound.
    #[error("the system cannot capture an app's sound")]
    Unsupported,
    /// The app is not there (any more).
    #[error("the app is gone")]
    Gone,
    /// The capture does not work.
    #[error("the sound could not be captured")]
    Failed,
}

/// What a [`Capture`] tells.
#[derive(Debug, PartialEq, Eq)]
pub enum Event<'a> {
    /// The capture runs.
    Started,
    /// The next 10 ms.
    Sound(&'a Block),
    /// The capture is over; the last event.
    Ended(SoundProblem),
}

/// Whether this system can give one app's sound. Blocks for a moment.
#[must_use]
pub fn available() -> bool {
    os::available()
}

/// The apps that have the sound output open, without this one: those that
/// play first, then by name. Blocks while the system is asked.
pub fn apps() -> Result<Vec<App>, SoundProblem> {
    let mut apps = os::apps()?;
    in_order(&mut apps);
    Ok(apps)
}

fn in_order(apps: &mut [App]) {
    apps.sort_by_cached_key(|app| {
        (
            !app.playing,
            app.name.to_lowercase(),
            app.id.process,
            app.id.program.clone(),
        )
    });
}

/// Tells the capture's thread to stop.
#[derive(Default)]
struct Stop {
    stopped: Mutex<bool>,
    wake: Condvar,
}

impl Stop {
    fn stop(&self) {
        *self.stopped.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.wake.notify_all();
    }

    fn stopped(&self) -> bool {
        *self.stopped.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits `most`, or until told to stop.
    fn wait(&self, most: Duration) {
        let stopped = self.stopped.lock().unwrap_or_else(PoisonError::into_inner);
        drop(
            self.wake
                .wait_timeout_while(stopped, most, |stopped| !*stopped),
        );
    }
}

type Sink = Box<dyn FnMut(Event<'_>) + Send>;

/// A running capture. Dropping it ends the capture within a tenth of a
/// second, without waiting for it.
pub struct Capture {
    stop: Arc<Stop>,
    _thread: JoinHandle<()>,
}

impl std::fmt::Debug for Capture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Capture")
    }
}

impl Capture {
    /// Starts capturing on a thread of its own, which calls `sink`. That must
    /// not block: the capture waits for it. While nothing plays there may be
    /// silence or no [`Event::Sound`] at all; so too for a moment when the
    /// system ends the capture and it is started anew.
    pub fn start(
        target: Target,
        sink: impl FnMut(Event<'_>) + Send + 'static,
    ) -> Result<Self, SoundProblem> {
        let stop = Arc::new(Stop::default());
        let (theirs, mut sink): (_, Sink) = (Arc::clone(&stop), Box::new(sink));
        let thread = std::thread::Builder::new()
            .name("oc-app-sound".into())
            .spawn(move || {
                if let Err(problem) = os::run(&target, &theirs, &mut sink) {
                    sink(Event::Ended(problem));
                }
            })
            .map_err(|error| {
                tracing::warn!(target: "owncord_platform", %error, "no thread for app sound");
                SoundProblem::Failed
            })?;
        Ok(Self {
            stop,
            _thread: thread,
        })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_that_play_come_first_then_by_name() {
        let app = |process, name: &str, playing| App {
            id: AppId {
                process,
                program: String::new(),
            },
            name: name.into(),
            icon: None,
            playing,
        };
        let mut apps = [
            app(1, "Zed", false),
            app(2, "spotify", true),
            app(3, "Audacity", false),
            app(4, "Foobar2000", true),
        ];
        in_order(&mut apps);
        let names = apps.each_ref().map(|a| a.name.as_str());
        assert_eq!(names, ["Foobar2000", "spotify", "Audacity", "Zed"]);
    }

    #[test]
    fn a_stop_ends_a_wait_at_once() {
        let stop = Arc::new(Stop::default());
        let (theirs, start) = (Arc::clone(&stop), std::time::Instant::now());
        let waiting = std::thread::spawn(move || theirs.wait(Duration::from_secs(60)));
        stop.stop();
        waiting.join().unwrap();
        assert!(stop.stopped() && start.elapsed() < Duration::from_secs(30));
    }
}
