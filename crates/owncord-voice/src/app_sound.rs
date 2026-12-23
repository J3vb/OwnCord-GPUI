//! The sound of other apps on this computer, captured for the call.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use owncord_platform::app_sound as system;
pub use owncord_platform::app_sound::{Block, SoundProblem};
use owncord_voice_api::{AppIcon, SoundApp, SoundAppId, SoundShareProblem, SoundTarget};
use tokio::sync::Notify;

/// What a running capture tells; called on its thread.
pub type Tell = Box<dyn FnMut(Told<'_>) + Send>;

/// What happened to a capture.
#[derive(Debug)]
pub enum Told<'a> {
    /// It runs.
    Started,
    /// The next 10 ms.
    Sound(&'a Block),
    /// It is over; the last thing told.
    Ended(SoundProblem),
}

/// Where the sound of other apps comes from.
pub trait AppSounds: Send + Sync + 'static {
    /// The apps that have the sound output open. Waits for the system.
    ///
    /// # Errors
    ///
    /// Why there is no list.
    fn apps(&self) -> Result<Vec<SoundApp>, SoundProblem>;

    /// Starts a capture on a thread of its own; dropping what this gives
    /// ends it soon, without waiting.
    ///
    /// # Errors
    ///
    /// Why it did not start.
    fn start(&self, target: &SoundTarget, tell: Tell)
    -> Result<Box<dyn Send + Sync>, SoundProblem>;
}

/// The apps the operating system knows.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemSounds;

impl AppSounds for SystemSounds {
    fn apps(&self) -> Result<Vec<SoundApp>, SoundProblem> {
        if !system::available() {
            return Err(SoundProblem::Unsupported);
        }
        Ok(system::apps()?.into_iter().map(app).collect())
    }

    fn start(
        &self,
        target: &SoundTarget,
        mut tell: Tell,
    ) -> Result<Box<dyn Send + Sync>, SoundProblem> {
        let target = match target {
            SoundTarget::Everything => system::Target::Everything,
            SoundTarget::Window { window, process } => system::Target::Window {
                window: *window,
                process: *process,
            },
            SoundTarget::App(id) => {
                system::Target::App(system::AppId::new(id.process, &*id.program))
            }
            _ => return Err(SoundProblem::Unsupported),
        };
        let capture = system::Capture::start(target, move |event| {
            tell(match event {
                system::Event::Started => Told::Started,
                system::Event::Sound(block) => Told::Sound(block),
                system::Event::Ended(problem) => Told::Ended(problem),
            });
        })?;
        Ok(Box::new(capture))
    }
}

fn app(app: system::App) -> SoundApp {
    let (process, program) = app.id.parts();
    SoundApp {
        id: SoundAppId {
            process,
            program: program.into(),
        },
        name: app.name.into(),
        icon: app.icon.map(|icon| AppIcon {
            width: icon.width,
            height: icon.height,
            rgba: icon.rgba.into(),
        }),
        playing: app.playing,
    }
}

pub(crate) fn problem(problem: SoundProblem) -> SoundShareProblem {
    match problem {
        SoundProblem::Unsupported => SoundShareProblem::Unsupported,
        SoundProblem::Gone => SoundShareProblem::AppGone,
        _ => SoundShareProblem::Failed,
    }
}

/// Takes captured sound: a published track.
pub(crate) trait SoundSink: Send + Sync + 'static {
    /// The next 10 ms, left and right in turn. Quick; never waits.
    fn sound(&self, block: &Block);
}

/// How a capture goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureState {
    Starting,
    Running,
    Ended(SoundProblem),
}

struct Shared {
    state: CaptureState,
    to: Option<Arc<dyn SoundSink>>,
}

/// A running capture of one target, whose sound goes to a track or nowhere.
pub(crate) struct SoundCapture {
    pub(crate) target: SoundTarget,
    shared: Arc<Mutex<Shared>>,
    _capture: Option<Box<dyn Send + Sync>>,
}

impl fmt::Debug for SoundCapture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SoundCapture").finish_non_exhaustive()
    }
}

impl SoundCapture {
    /// Captures `target`; `changed` is notified when [`Self::state`] changes.
    pub(crate) fn start(from: &dyn AppSounds, target: SoundTarget, changed: Arc<Notify>) -> Self {
        let shared = Arc::new(Mutex::new(Shared {
            state: CaptureState::Starting,
            to: None,
        }));
        let theirs = shared.clone();
        let started = from.start(
            &target,
            Box::new(move |told| {
                let mut shared = theirs.lock().unwrap_or_else(PoisonError::into_inner);
                match told {
                    Told::Sound(block) => {
                        // Under the lock: once `send_to` returned, nothing
                        // reaches the track before.
                        if let Some(to) = &shared.to {
                            to.sound(block);
                        }
                        return;
                    }
                    Told::Started => shared.state = CaptureState::Running,
                    Told::Ended(problem) => shared.state = CaptureState::Ended(problem),
                }
                drop(shared);
                changed.notify_one();
            }),
        );
        let capture = match started {
            Ok(capture) => Some(capture),
            Err(problem) => {
                let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
                shared.state = CaptureState::Ended(problem);
                None
            }
        };
        Self {
            target,
            shared,
            _capture: capture,
        }
    }

    pub(crate) fn state(&self) -> CaptureState {
        self.shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .state
    }

    /// Where the sound goes from now on.
    pub(crate) fn send_to(&self, to: Option<Arc<dyn SoundSink>>) {
        self.shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .to = to;
    }
}

impl Drop for SoundCapture {
    /// The capture's thread may tell a little more; it goes nowhere.
    fn drop(&mut self) {
        self.send_to(None);
    }
}
