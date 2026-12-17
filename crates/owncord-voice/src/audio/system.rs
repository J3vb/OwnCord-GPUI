//! [`SystemAudio`]: the audio path on the machine's devices.
//!
//! One device thread (`oc-audio`) opens, switches and closes streams, so
//! the engine task never waits on a device: its calls only queue a command
//! or touch wait-free state. The thread falls back to the default device
//! when the chosen one is missing or its stream breaks, follows a moved
//! default, and returns to a chosen device that comes back.
//!
//! Device selection, fallback and following port the rules of J3vb/OwnCord
//! `Client/src-tauri/src/native_voice/playout.rs` (`switch_output`,
//! `Watcher`), `capture.rs` (`Capture::set_device`) and `hotplug.rs`
//! (AGPL-3.0), on one thread instead of a watcher thread per stream.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

use owncord_proto::UserId;
use owncord_voice_api::{DeviceId, DeviceInfo, DeviceKind, DeviceSelection, PeerVolume};
use tokio::sync::mpsc;

use super::backend::{Backend, BackendFactory, Direction, OpenStream};
use super::capture::{CaptureShared, FrameSink, PassThrough, Sender, StageFactory};
use super::frames::{CHECK_EVERY, FOLLOW_EVERY};
use super::host::CpalHost;
use super::mixer::{MixerControl, PeerFeed, PeerKey, SharedMixer, mixer};
use super::{AUDIO_EVENTS, AudioEvent, AudioIo};

/// Commands to the device thread. Bounded; a full queue drops a command,
/// and the state it carries is read again on the next one.
const COMMANDS: usize = 64;

enum Cmd {
    /// Re-read the wanted state (selection, call, capture) and apply it.
    Apply,
    /// List devices again.
    Refresh,
    Stop,
}

/// What the device thread should do, written by the control side.
#[derive(Debug, Clone, Default)]
struct Wanted {
    selection: DeviceSelection,
    /// A call is running: playout open.
    call: bool,
    /// The microphone is published and not muted: capture open.
    capture: bool,
}

/// State shared between the control side and the device thread.
struct Shared {
    wanted: Mutex<Wanted>,
    devices: Mutex<Arc<[DeviceInfo]>>,
    mixer: Arc<SharedMixer>,
    capture: Arc<CaptureShared>,
    events: mpsc::Sender<AudioEvent>,
}

impl Shared {
    fn wanted(&self) -> Wanted {
        self.wanted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

struct Worker {
    commands: SyncSender<Cmd>,
    thread: Option<JoinHandle<()>>,
}

/// The audio path on the machine's devices (cpal). Construct one per app
/// with [`SystemAudio::new`] and hand it to `LiveKitEngine::start`.
pub struct SystemAudio {
    shared: Arc<Shared>,
    control: Mutex<MixerControl>,
    factory: Mutex<Option<BackendFactory>>,
    worker: Mutex<Option<Worker>>,
    events: Mutex<Option<mpsc::Receiver<AudioEvent>>>,
    muted: AtomicBool,
}

impl std::fmt::Debug for SystemAudio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SystemAudio").finish_non_exhaustive()
    }
}

impl SystemAudio {
    /// The audio path on cpal's preferred host. Nothing is opened until the
    /// first device list or call.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::with_backend(
            Box::new(|| Box::new(CpalHost::new()) as Box<dyn Backend>),
            Arc::new(|| Box::new(PassThrough)),
        ))
    }

    pub(crate) fn with_backend(factory: BackendFactory, stage: StageFactory) -> Self {
        let (events_tx, events) = mpsc::channel(AUDIO_EVENTS);
        let (shared_mixer, control) = mixer();
        Self {
            shared: Arc::new(Shared {
                wanted: Mutex::new(Wanted::default()),
                devices: Mutex::new(Arc::from(Vec::new())),
                mixer: Arc::new(shared_mixer),
                capture: Arc::new(CaptureShared::new(events_tx.clone(), stage)),
                events: events_tx,
            }),
            control: Mutex::new(control),
            factory: Mutex::new(Some(factory)),
            worker: Mutex::new(None),
            events: Mutex::new(Some(events)),
            muted: AtomicBool::new(false),
        }
    }

    #[cfg(test)]
    pub(crate) fn mixer(&self) -> &Arc<SharedMixer> {
        &self.shared.mixer
    }

    fn control(&self) -> std::sync::MutexGuard<'_, MixerControl> {
        self.control.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues `cmd` for the device thread, starting it on first use.
    fn command(&self, cmd: Cmd) {
        let mut worker = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
        if worker.is_none() {
            let factory = self
                .factory
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            let Some(factory) = factory else {
                return;
            };
            let (commands, inbox) = sync_channel(COMMANDS);
            let shared = self.shared.clone();
            let spawned = std::thread::Builder::new()
                .name("oc-audio".into())
                .spawn(move || DeviceThread::new(factory(), shared).run(&inbox));
            match spawned {
                Ok(thread) => {
                    *worker = Some(Worker {
                        commands,
                        thread: Some(thread),
                    });
                }
                Err(e) => {
                    tracing::warn!(target: "owncord_voice", error = %e, "audio thread did not start");
                    return;
                }
            }
        }
        if let Some(w) = worker.as_ref() {
            match w.commands.try_send(cmd) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => {}
                // A queued Apply reads the latest wanted state anyway.
                Err(TrySendError::Full(_)) => {}
            }
        }
    }

    fn update(&self, f: impl FnOnce(&mut Wanted)) {
        f(&mut self
            .shared
            .wanted
            .lock()
            .unwrap_or_else(PoisonError::into_inner));
        self.command(Cmd::Apply);
    }

    fn capture_wanted(&self) -> bool {
        self.shared.capture.has_sink() && !self.muted.load(Ordering::Acquire)
    }
}

impl Drop for SystemAudio {
    fn drop(&mut self) {
        let worker = self
            .worker
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(mut w) = worker {
            // The queue may be full: the thread also stops when it closes.
            drop(w.commands.try_send(Cmd::Stop));
            drop(w.commands);
            if let Some(thread) = w.thread.take() {
                drop(thread.join());
            }
        }
    }
}

impl AudioIo for SystemAudio {
    fn devices(&self) -> Vec<DeviceInfo> {
        self.command(Cmd::Refresh);
        self.shared
            .devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .to_vec()
    }

    fn select(&self, devices: &DeviceSelection) {
        self.update(|w| w.selection = devices.clone());
    }

    fn set_muted(&self, muted: bool) {
        // Silence first, at once; the stream closes on the device thread.
        self.muted.store(muted, Ordering::Release);
        self.shared.capture.set_muted(muted);
        let capture = self.capture_wanted();
        self.update(|w| w.capture = capture);
    }

    fn set_deafened(&self, deafened: bool) {
        self.control().set_deafened(deafened);
    }

    fn set_volume(&self, user: UserId, volume: PeerVolume) {
        self.control()
            .set_gain(user, f32::from(volume.percent()) / 100.0);
    }

    fn captures(&self) -> bool {
        true
    }

    fn start_call(&self) {
        self.muted.store(false, Ordering::Release);
        self.shared.capture.set_muted(false);
        self.update(|w| w.call = true);
    }

    fn end_call(&self) {
        self.shared.capture.set_sink(None);
        self.control().reset();
        self.update(|w| {
            w.call = false;
            w.capture = false;
        });
    }

    fn attach_microphone(&self, sink: Option<Arc<dyn FrameSink>>) {
        self.shared.capture.set_sink(sink);
        let capture = self.capture_wanted();
        self.update(|w| w.capture = capture);
    }

    fn add_peer(&self, user: Option<UserId>) -> Option<PeerFeed> {
        Some(self.control().add(user))
    }

    fn remove_peer(&self, key: PeerKey) {
        self.control().remove(key);
    }

    fn take_events(&self) -> Option<mpsc::Receiver<AudioEvent>> {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

// ── Device thread ───────────────────────────────────────────────────────────

/// An open stream and the device it is on.
struct Open {
    device: DeviceId,
    failed: Arc<AtomicBool>,
    /// The capture's sender thread; dropped after the stream.
    sender: Option<Sender>,
    stream: Option<OpenStream>,
}

impl Drop for Open {
    fn drop(&mut self) {
        // The stream stops calling back before its sender thread ends.
        drop(self.stream.take());
        drop(self.sender.take());
    }
}

/// The device `selected` resolves to in `listed`: itself when listed, else
/// the default (the first listed when none is marked). The flag says
/// whether that was a fallback from a chosen device.
pub(crate) fn resolve(
    selected: Option<&DeviceId>,
    listed: &[DeviceInfo],
) -> Option<(DeviceId, bool)> {
    if let Some(id) = selected
        && listed.iter().any(|d| d.id == *id)
    {
        return Some((id.clone(), false));
    }
    listed
        .iter()
        .find(|d| d.is_default)
        .or_else(|| listed.first())
        .map(|d| (d.id.clone(), selected.is_some()))
}

struct DeviceThread {
    backend: Box<dyn Backend>,
    shared: Arc<Shared>,
    wanted: Wanted,
    inputs: Vec<DeviceInfo>,
    outputs: Vec<DeviceInfo>,
    input: Option<Open>,
    output: Option<Open>,
    /// A failure to open was reported for this direction and not yet
    /// followed by a success.
    reported: [bool; 2],
}

const fn slot(direction: Direction) -> usize {
    match direction {
        Direction::Input => 0,
        Direction::Output => 1,
    }
}

impl DeviceThread {
    fn new(backend: Box<dyn Backend>, shared: Arc<Shared>) -> Self {
        Self {
            backend,
            shared,
            wanted: Wanted::default(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            input: None,
            output: None,
            reported: [false; 2],
        }
    }

    fn run(mut self, inbox: &Receiver<Cmd>) {
        self.refresh();
        let mut follow_at = Instant::now() + FOLLOW_EVERY;
        loop {
            match inbox.recv_timeout(CHECK_EVERY) {
                Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(Cmd::Apply) => {
                    let before = std::mem::replace(&mut self.wanted, self.shared.wanted());
                    if before.selection != self.wanted.selection {
                        self.refresh();
                    }
                    self.apply(before.selection != self.wanted.selection);
                }
                Ok(Cmd::Refresh) => self.refresh(),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.recover();
            if Instant::now() >= follow_at {
                follow_at = Instant::now() + FOLLOW_EVERY;
                self.refresh();
                self.apply(true);
            }
        }
        // Capture first: its sender must not outlive the call's sink.
        self.input = None;
        self.output = None;
    }

    /// Lists both directions and publishes the list. A host that does not
    /// answer keeps the last list.
    fn refresh(&mut self) {
        if let Ok(list) = self.backend.list(Direction::Input) {
            self.inputs = list;
        }
        if let Ok(list) = self.backend.list(Direction::Output) {
            self.outputs = list;
        }
        let all: Arc<[DeviceInfo]> = self.inputs.iter().chain(&self.outputs).cloned().collect();
        *self
            .shared
            .devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = all;
    }

    fn want(&self, direction: Direction) -> bool {
        match direction {
            Direction::Input => self.wanted.call && self.wanted.capture,
            Direction::Output => self.wanted.call,
        }
    }

    fn open_slot(&mut self, direction: Direction) -> &mut Option<Open> {
        match direction {
            Direction::Input => &mut self.input,
            Direction::Output => &mut self.output,
        }
    }

    fn target(&self, direction: Direction) -> Option<(DeviceId, bool)> {
        match direction {
            Direction::Input => resolve(self.wanted.selection.input.as_ref(), &self.inputs),
            Direction::Output => resolve(self.wanted.selection.output.as_ref(), &self.outputs),
        }
    }

    /// Brings both streams to the wanted state. `follow` also moves a
    /// running stream to the device its selection resolves to now (a new
    /// choice, a moved default, a chosen device that came back).
    fn apply(&mut self, follow: bool) {
        for direction in [Direction::Input, Direction::Output] {
            let wanted = self.want(direction);
            let open = self.open_slot(direction).as_ref().map(|o| o.device.clone());
            match (wanted, open) {
                (false, Some(_)) => *self.open_slot(direction) = None,
                (true, None) => self.open(direction),
                (true, Some(on))
                    if follow && self.target(direction).is_some_and(|(t, _)| t != on) =>
                {
                    self.open(direction);
                }
                _ => {}
            }
        }
    }

    /// Reopens a stream the host reported broken, on its device or the
    /// fallback (the device may be gone).
    fn recover(&mut self) {
        for direction in [Direction::Input, Direction::Output] {
            let failed = self
                .open_slot(direction)
                .as_ref()
                .is_some_and(|o| o.failed.load(Ordering::Acquire));
            if failed {
                tracing::info!(target: "owncord_voice", ?direction, "audio stream broke; reopening");
                *self.open_slot(direction) = None;
                self.refresh();
                if self.want(direction) {
                    self.open(direction);
                }
            }
        }
    }

    /// Opens `direction` on the device its selection resolves to, falling
    /// back to the default when that does not open. Capture closes the old
    /// stream first (two would both send); playout opens the new one first,
    /// so a device that fails to open leaves sound playing.
    fn open(&mut self, direction: Direction) {
        if direction == Direction::Input {
            self.input = None;
        }
        let default = match direction {
            Direction::Input => resolve(None, &self.inputs),
            Direction::Output => resolve(None, &self.outputs),
        }
        .map(|(d, _)| d);
        let mut candidates: Vec<DeviceId> = Vec::new();
        if let Some((target, fell_back)) = self.target(direction) {
            if fell_back {
                tracing::info!(target: "owncord_voice", ?direction, "chosen audio device missing; using the default");
            }
            candidates.push(target);
        }
        if let Some(default) = default
            && !candidates.contains(&default)
        {
            candidates.push(default);
        }
        for device in candidates {
            match self.open_on(direction, &device) {
                Ok(open) => {
                    *self.open_slot(direction) = Some(open);
                    self.reported[slot(direction)] = false;
                    return;
                }
                Err(e) => {
                    tracing::warn!(target: "owncord_voice", ?direction, error = %e, "audio device did not open");
                }
            }
        }
        if self.open_slot(direction).is_none() && !self.reported[slot(direction)] {
            self.reported[slot(direction)] = true;
            let kind = match direction {
                Direction::Input => DeviceKind::AudioInput,
                Direction::Output => DeviceKind::AudioOutput,
            };
            let _ = self.shared.events.try_send(AudioEvent::DeviceFailed(kind));
        }
    }

    fn open_on(
        &mut self,
        direction: Direction,
        device: &DeviceId,
    ) -> Result<Open, super::backend::BackendError> {
        let failed = Arc::new(AtomicBool::new(false));
        match direction {
            Direction::Input => {
                let (sender, mut front) = Sender::start(&self.shared.capture)
                    .map_err(|e| super::backend::BackendError(e.to_string()))?;
                let stream = self.backend.open_input(
                    device,
                    Box::new(move |data, channels| front.on_input(data, channels)),
                    failed.clone(),
                )?;
                Ok(Open {
                    device: device.clone(),
                    failed,
                    sender: Some(sender),
                    stream: Some(stream),
                })
            }
            Direction::Output => {
                let mixer = self.shared.mixer.clone();
                let stream = self.backend.open_output(
                    device,
                    Box::new(move |out, channels| mixer.render(out, channels)),
                    failed.clone(),
                )?;
                Ok(Open {
                    device: device.clone(),
                    failed,
                    sender: None,
                    stream: Some(stream),
                })
            }
        }
    }
}
