//! [`SystemAudio`]: the audio path on the machine's devices.
//!
//! One device thread (`oc-audio`) opens, switches and closes streams, so
//! the engine task never waits on a device: its calls only write the wanted
//! state, wake the thread, or touch wait-free state. The thread falls back
//! to the default device when the chosen one is missing, does not open or
//! keeps breaking, follows a moved default, and returns to a chosen device
//! that comes back. When the sound server restarts it opens both streams
//! anew on the new connection.
//!
//! Device selection, fallback and following port the rules of J3vb/OwnCord
//! `Client/src-tauri/src/native_voice/playout.rs` (`switch_output`,
//! `Watcher`), `capture.rs` (`Capture::set_device`) and `hotplug.rs`
//! (AGPL-3.0), on one thread instead of a watcher thread per stream.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use owncord_proto::UserId;
use owncord_voice_api::{
    AudioProcessing, DeviceId, DeviceInfo, DeviceKind, DeviceReport, DeviceSelection, DeviceStatus,
    MicLevel, PeerVolume, TalkGate,
};
use tokio::sync::mpsc;

use super::backend::{
    Backend, BackendError, BackendFactory, Direction, InputCallback, OpenStream, StreamHealth,
};
use super::beside::Beside;
use super::capture::{CaptureShared, FrameSink, Sender, StageFactory};
use super::frames::{CHECK_EVERY, FOLLOW_EVERY};
use super::host::CpalHost;
use super::mixer::{MixerControl, PeerFeed, PeerKey, SharedMixer, Sound, mixer};
use super::process::{Processing, Processor};
use super::{AUDIO_EVENTS, AudioEvent, AudioIo};

/// How long a fresh device list is waited for, and how often the device
/// thread is checked meanwhile.
const LIST_WAIT: Duration = Duration::from_secs(3);
const LIST_STEP: Duration = Duration::from_millis(100);

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Commands to the device thread. Wakes are coalesced (at most one is
/// queued), so the queue only ever holds a wake and the stop.
const COMMANDS: usize = 4;

enum Cmd {
    /// Look at the shared state again (wanted state, device list request).
    Wake,
    Stop,
}

/// A stream that breaks this many times on one device within
/// [`BREAK_WINDOW`] is given up for the call: the thread falls back.
pub(crate) const MAX_BREAKS: usize = 5;

/// The window [`MAX_BREAKS`] counts in.
pub(crate) const BREAK_WINDOW: Duration = Duration::from_secs(60);

/// Reopening after the n-th break waits `CHECK_EVERY * 2^(n-1)`.
fn break_delay(breaks: usize) -> Duration {
    let shift = u32::try_from(breaks.saturating_sub(1))
        .unwrap_or(u32::MAX)
        .min(4);
    CHECK_EVERY * (1 << shift)
}

/// How long devices that failed stay skipped while no stream plays for
/// their lane (short in tests, so they need not wait).
pub(crate) const REFUSE_EXPIRY: Duration = if cfg!(test) {
    Duration::from_secs(1)
} else {
    Duration::from_secs(15)
};

/// A stream that runs this long after its direction was reported failed is
/// reported working (short in tests).
pub(crate) const SETTLE: Duration = if cfg!(test) {
    Duration::from_millis(300)
} else {
    Duration::from_secs(3)
};

/// The most often one direction logs a warning (a device that will not
/// open, a stream that breaks, glitches).
const WARN_EVERY: Duration = Duration::from_secs(60);

/// What the device thread should do, written by the control side.
#[derive(Debug, Clone, Default)]
struct Wanted {
    selection: DeviceSelection,
    /// The call that is running: playout open.
    call: Option<u64>,
    /// The microphone is published and not muted: capture open.
    capture: bool,
    /// The settings show the microphone's level: capture open outside a
    /// call too, with nowhere to send to.
    watch: bool,
}

impl Wanted {
    /// Whether any stream may be open.
    fn active(&self) -> bool {
        self.call.is_some() || self.watch
    }
}

/// State shared between the control side and the device thread.
struct Shared {
    wanted: Mutex<Wanted>,
    /// A device list was asked for since the thread last listed.
    refresh: AtomicBool,
    /// Fresh lists asked for, and the last of them answered.
    asked: AtomicU64,
    served: Mutex<u64>,
    listed: Condvar,
    /// A wake is queued and not yet taken.
    wake: AtomicBool,
    devices: Mutex<Arc<[DeviceInfo]>>,
    mixer: Arc<SharedMixer>,
    /// The mixer's control side: the engine's calls and the device thread
    /// (which sends what the command ring had no room for) both use it.
    control: Mutex<MixerControl>,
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

    fn control(&self) -> MutexGuard<'_, MixerControl> {
        self.control.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells the engine about a device of `call` (`None`: nobody listens);
    /// never waits.
    fn report(&self, call: Option<u64>, kind: DeviceKind, status: DeviceStatus) {
        if let Some(call) = call {
            let report = DeviceReport { kind, status };
            let _ = self.events.try_send(AudioEvent::Device { call, report });
        }
    }
}

struct Worker {
    commands: SyncSender<Cmd>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn ended(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

/// The audio path on the machine's devices (cpal). Construct one per app
/// with [`SystemAudio::new`] and hand it to `LiveKitEngine::start`.
pub struct SystemAudio {
    shared: Arc<Shared>,
    factory: BackendFactory,
    worker: Mutex<Option<Worker>>,
    events: Mutex<Option<mpsc::Receiver<AudioEvent>>>,
    muted: AtomicBool,
    /// The device thread was found gone and that was reported. It is not
    /// started again before the next call.
    lost: AtomicBool,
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
        let audio = Self::with_backend(
            Arc::new(|| Box::new(CpalHost::new()) as Box<dyn Backend>),
            Arc::new(|processing| Box::new(Processor::new(processing.clone()))),
        );
        audio.shared.mixer.hear(Beside::app());
        Arc::new(audio)
    }

    pub(crate) fn with_backend(factory: BackendFactory, stage: StageFactory) -> Self {
        let (events_tx, events) = mpsc::channel(AUDIO_EVENTS);
        let (shared_mixer, control, played) = mixer();
        let processing = Arc::new(Processing::new(played));
        Self {
            shared: Arc::new(Shared {
                wanted: Mutex::new(Wanted::default()),
                refresh: AtomicBool::new(false),
                asked: AtomicU64::new(0),
                served: Mutex::new(0),
                listed: Condvar::new(),
                wake: AtomicBool::new(false),
                devices: Mutex::new(Arc::from(Vec::new())),
                mixer: Arc::new(shared_mixer),
                control: Mutex::new(control),
                capture: Arc::new(CaptureShared::new(events_tx.clone(), stage, processing)),
                events: events_tx,
            }),
            factory,
            worker: Mutex::new(None),
            events: Mutex::new(Some(events)),
            muted: AtomicBool::new(false),
            lost: AtomicBool::new(false),
        }
    }

    #[cfg(test)]
    pub(crate) fn mixer(&self) -> &Arc<SharedMixer> {
        &self.shared.mixer
    }

    /// Wakes the device thread, starting it on first use. A wake already
    /// queued covers this one: the thread reads the shared state after
    /// taking it.
    fn wake(&self) {
        let mut worker = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
        if worker.is_none() {
            if self.lost.load(Ordering::Acquire) {
                return;
            }
            let factory = self.factory.clone();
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
                    drop(worker);
                    self.report_lost();
                    return;
                }
            }
        }
        if worker.as_ref().is_some_and(Worker::ended) {
            drop(worker);
            self.report_lost();
            return;
        }
        if self.shared.wake.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Some(w) = worker.as_ref() {
            match w.commands.try_send(Cmd::Wake) {
                // Full: a command is queued, so the thread wakes and reads
                // the shared state anyway.
                Ok(()) | Err(TrySendError::Full(_)) => {}
                Err(TrySendError::Disconnected(_)) => {
                    drop(worker);
                    self.report_lost();
                }
            }
        }
    }

    /// The device thread is gone (it could not start, or it ended): no
    /// stream opens any more. Reported to the engine once per call.
    fn report_lost(&self) {
        if !self.lost.swap(true, Ordering::AcqRel) {
            tracing::warn!(target: "owncord_voice", "audio device thread is not running");
            let call = self.shared.wanted().call;
            for kind in [DeviceKind::AudioOutput, DeviceKind::AudioInput] {
                self.shared.report(call, kind, DeviceStatus::Failed);
            }
        }
    }

    fn update(&self, f: impl FnOnce(&mut Wanted)) {
        f(&mut self
            .shared
            .wanted
            .lock()
            .unwrap_or_else(PoisonError::into_inner));
        self.wake();
    }

    /// Lets a device thread that is gone start once more: per call, and
    /// when the settings want the microphone's level.
    fn revive(&self) {
        let mut worker = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
        if worker.as_ref().is_some_and(Worker::ended) {
            *worker = None;
        }
        self.lost.store(false, Ordering::Release);
    }

    fn running(&self) -> bool {
        lock(&self.worker).as_ref().is_some_and(|w| !w.ended())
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
        self.shared.refresh.store(true, Ordering::Release);
        self.wake();
        self.shared
            .devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .to_vec()
    }

    fn listed_devices(&self) -> Vec<DeviceInfo> {
        let ticket = self.shared.asked.fetch_add(1, Ordering::SeqCst) + 1;
        self.shared.refresh.store(true, Ordering::Release);
        self.wake();
        let until = Instant::now() + LIST_WAIT;
        let mut served = lock(&self.shared.served);
        while *served < ticket && Instant::now() < until && self.running() {
            let waited = self.shared.listed.wait_timeout(served, LIST_STEP);
            served = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        drop(served);
        lock(&self.shared.devices).to_vec()
    }

    fn select(&self, devices: &DeviceSelection) {
        self.update(|w| w.selection = devices.clone());
    }

    fn set_processing(&self, processing: &AudioProcessing) {
        self.shared.capture.processing.set(*processing);
        self.shared
            .control()
            .set_master(f32::from(processing.output_volume.percent()) / 100.0);
    }

    fn watch_microphone(&self, on: bool) {
        if on && self.shared.wanted().call.is_none() {
            self.revive();
        }
        self.update(|w| w.watch = on);
    }

    fn mic_level(&self) -> Option<MicLevel> {
        self.shared.capture.processing.take_level()
    }

    fn set_talk(&self, gate: TalkGate) {
        self.shared.capture.processing.set_talk(gate);
    }

    fn set_muted(&self, muted: bool) {
        // Silence first, at once; the stream closes on the device thread.
        self.muted.store(muted, Ordering::Release);
        self.shared.capture.set_muted(muted);
        let capture = self.capture_wanted();
        self.update(|w| w.capture = capture);
    }

    fn set_deafened(&self, deafened: bool) {
        self.shared.control().set_deafened(deafened);
    }

    fn set_volume(&self, user: UserId, sound: Sound, volume: PeerVolume) {
        self.shared
            .control()
            .set_gain(user, sound, f32::from(volume.percent()) / 100.0);
    }

    fn captures(&self) -> bool {
        true
    }

    fn start_call(&self, call: u64) {
        self.muted.store(false, Ordering::Release);
        self.shared.capture.set_muted(false);
        self.revive();
        self.update(|w| w.call = Some(call));
    }

    fn end_call(&self) {
        self.shared.capture.set_sink(None);
        // The mute was the call's; with no sink nothing can be sent.
        self.shared.capture.set_muted(false);
        self.shared.control().reset();
        self.update(|w| {
            w.call = None;
            w.capture = false;
        });
    }

    fn attach_microphone(&self, sink: Option<Arc<dyn FrameSink>>) {
        self.shared.capture.set_sink(sink);
        let capture = self.capture_wanted();
        self.update(|w| w.capture = capture);
    }

    fn add_peer(&self, user: Option<UserId>, sound: Sound) -> Option<PeerFeed> {
        Some(self.shared.control().add(user, sound))
    }

    fn remove_peer(&self, key: PeerKey) {
        self.shared.control().remove(key);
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
    health: Arc<StreamHealth>,
    since: Instant,
    /// Glitches already logged.
    glitches: u64,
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

/// At most one warning per [`WARN_EVERY`].
#[derive(Debug, Default)]
struct Throttle(Option<Instant>);

impl Throttle {
    fn ready(&mut self, now: Instant) -> bool {
        if self
            .0
            .is_some_and(|last| now.duration_since(last) < WARN_EVERY)
        {
            return false;
        }
        self.0 = Some(now);
        true
    }
}

/// One direction's stream and what the thread remembers about it.
#[derive(Default)]
struct Lane {
    open: Option<Open>,
    /// Devices that did not open, or whose stream kept breaking: skipped
    /// while another device plays for this lane, until they leave the list
    /// (and return), the selection changes or a new call starts. With no
    /// stream open they are tried again at `expire_at`.
    refused: Vec<DeviceId>,
    /// When the refusals of a lane with no open stream lapse.
    expire_at: Option<Instant>,
    /// The device the counted breaks were on, and when they happened.
    broke_on: Option<DeviceId>,
    breaks: Vec<Instant>,
    /// No reopen before this (after a break).
    retry_at: Option<Instant>,
    /// A failure was reported to the engine and no stream has run for
    /// [`SETTLE`] since.
    reported: bool,
    /// The device the stream before was on: opening another one because it
    /// is gone tells the engine that this lane switched.
    left: Option<DeviceId>,
    /// The chosen device the engine was told another one plays for.
    passed_over: Option<DeviceId>,
    warn: Throttle,
    glitch_note: Throttle,
}

impl Lane {
    /// Forgets every failure (a new call or a new choice).
    fn forgive(&mut self) {
        self.retry();
        self.reported = false;
        self.left = None;
        self.passed_over = None;
    }

    /// Lets every device be tried again at once.
    fn retry(&mut self) {
        self.refused.clear();
        self.expire_at = None;
        self.broke_on = None;
        self.breaks.clear();
        self.retry_at = None;
    }
}

fn kind_of(direction: Direction) -> DeviceKind {
    match direction {
        Direction::Input => DeviceKind::AudioInput,
        Direction::Output => DeviceKind::AudioOutput,
    }
}

struct DeviceThread {
    backend: Box<dyn Backend>,
    shared: Arc<Shared>,
    wanted: Wanted,
    inputs: Vec<DeviceInfo>,
    outputs: Vec<DeviceInfo>,
    input: Lane,
    output: Lane,
}

impl DeviceThread {
    fn new(backend: Box<dyn Backend>, shared: Arc<Shared>) -> Self {
        Self {
            backend,
            shared,
            wanted: Wanted::default(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            input: Lane::default(),
            output: Lane::default(),
        }
    }

    /// One turn per wake, and every [`CHECK_EVERY`] while a call runs or a
    /// stream is open; between calls it sleeps until woken.
    fn run(mut self, inbox: &Receiver<Cmd>) {
        self.refresh();
        let mut follow_at = Instant::now() + FOLLOW_EVERY;
        loop {
            // Cleared before reading: a change made after this wakes again.
            self.shared.wake.store(false, Ordering::Release);
            if self.shared.refresh.swap(false, Ordering::AcqRel) {
                self.refresh();
            }
            let mut follow = self.sync();
            let now = Instant::now();
            self.recover(now);
            if self.wanted.active() && now >= follow_at {
                follow_at = now + FOLLOW_EVERY;
                self.refresh();
                follow = true;
            }
            self.apply(follow, now);
            self.watch(now);
            self.shared.control().flush();
            let busy =
                self.wanted.active() || self.input.open.is_some() || self.output.open.is_some();
            let cmd = if busy {
                inbox.recv_timeout(CHECK_EVERY)
            } else {
                inbox.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match cmd {
                Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(Cmd::Wake) | Err(RecvTimeoutError::Timeout) => {}
            }
        }
        // Capture first: its sender must not outlive the call's sink.
        self.input.open = None;
        self.output.open = None;
    }

    /// Takes the wanted state. A new call or a new choice forgives earlier
    /// failures; a new choice also lists devices again. Returns whether the
    /// running streams should follow their selection now.
    fn sync(&mut self) -> bool {
        let before = std::mem::replace(&mut self.wanted, self.shared.wanted());
        // A microphone stream never outlives what it was opened for: the
        // settings' level, or one call.
        if self.wanted.call != before.call {
            self.input.open = None;
        }
        // By name: the end of the call before may have gone unseen.
        if self.wanted.call.is_some() && self.wanted.call != before.call {
            self.input.forgive();
            self.output.forgive();
        }
        if self.wanted.watch && !before.watch && self.wanted.call.is_none() {
            self.input.forgive();
        }
        let input = before.selection.input != self.wanted.selection.input;
        let output = before.selection.output != self.wanted.selection.output;
        if input {
            self.input.forgive();
        }
        if output {
            self.output.forgive();
        }
        if input || output {
            self.refresh();
        }
        input || output
    }

    /// Lists both directions and publishes the list. A host that does not
    /// answer keeps the last list. A refused device that left the list is
    /// forgotten, so it is tried again when it returns. On a new connection
    /// to the sound server both streams are opened anew.
    fn refresh(&mut self) {
        let ticket = self.shared.asked.load(Ordering::SeqCst);
        if let Ok(list) = self.backend.list(Direction::Input) {
            self.inputs = list;
        }
        if let Ok(list) = self.backend.list(Direction::Output) {
            self.outputs = list;
        }
        if self.backend.renewed() {
            for lane in [&mut self.input, &mut self.output] {
                lane.open = None;
                lane.retry();
            }
        }
        for (lane, listed) in [
            (&mut self.input, &self.inputs),
            (&mut self.output, &self.outputs),
        ] {
            lane.refused.retain(|d| listed.iter().any(|l| l.id == *d));
        }
        let all: Arc<[DeviceInfo]> = self.inputs.iter().chain(&self.outputs).cloned().collect();
        *self
            .shared
            .devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = all;
        *lock(&self.shared.served) = ticket;
        self.shared.listed.notify_all();
    }

    fn want(&self, direction: Direction) -> bool {
        match direction {
            // In a call its own rules hold: a mute closes the microphone
            // whoever watches it.
            Direction::Input => match self.wanted.call {
                Some(_) => self.wanted.capture,
                None => self.wanted.watch,
            },
            Direction::Output => self.wanted.call.is_some(),
        }
    }

    fn lane(&mut self, direction: Direction) -> &mut Lane {
        match direction {
            Direction::Input => &mut self.input,
            Direction::Output => &mut self.output,
        }
    }

    /// The device `direction` should be on: its selection resolved among
    /// the listed devices not refused. The flag says it is a fallback.
    fn target(&self, direction: Direction) -> Option<(DeviceId, bool)> {
        let (selected, listed, lane) = match direction {
            Direction::Input => (
                self.wanted.selection.input.as_ref(),
                &self.inputs,
                &self.input,
            ),
            Direction::Output => (
                self.wanted.selection.output.as_ref(),
                &self.outputs,
                &self.output,
            ),
        };
        let usable: Vec<DeviceInfo> = listed
            .iter()
            .filter(|d| !lane.refused.contains(&d.id))
            .cloned()
            .collect();
        resolve(selected, &usable)
    }

    /// Brings both streams to the wanted state. `follow` also moves a
    /// running stream to the device its selection resolves to now (a new
    /// choice, a moved default, a chosen device that came back). The output
    /// first: a microphone that does not answer takes five seconds. The
    /// device a stream leaves is noted, for [`Self::opened_on`]: one that was
    /// unplugged need not have reported it, as a sound server moves the
    /// stream to another device without a word.
    fn apply(&mut self, follow: bool, now: Instant) {
        for direction in [Direction::Output, Direction::Input] {
            let wanted = self.want(direction);
            let open = self.lane(direction).open.as_ref().map(|o| o.device.clone());
            match (wanted, open) {
                (false, Some(on)) => {
                    let lane = self.lane(direction);
                    lane.open = None;
                    lane.left = Some(on);
                }
                (true, None) => self.open(direction, now),
                (true, Some(on))
                    if follow && self.target(direction).is_some_and(|(t, _)| t != on) =>
                {
                    self.lane(direction).left = Some(on);
                    self.open(direction, now);
                }
                _ => {}
            }
        }
    }

    /// Closes a stream the host reported broken. It is reopened (on its
    /// device or the fallback) after a delay that doubles with each break;
    /// a device that breaks [`MAX_BREAKS`] times within [`BREAK_WINDOW`] is
    /// given up.
    fn recover(&mut self, now: Instant) {
        let mut broke = false;
        for direction in [Direction::Input, Direction::Output] {
            let lane = self.lane(direction);
            let Some(device) = lane
                .open
                .as_ref()
                .filter(|o| o.health.failed() || o.sender.as_ref().is_some_and(Sender::ended))
                .map(|o| o.device.clone())
            else {
                continue;
            };
            lane.open = None;
            lane.left = Some(device.clone());
            if lane.broke_on.as_ref() != Some(&device) {
                lane.broke_on = Some(device.clone());
                lane.breaks.clear();
            }
            lane.breaks
                .retain(|t| now.duration_since(*t) < BREAK_WINDOW);
            lane.breaks.push(now);
            let breaks = lane.breaks.len();
            if breaks >= MAX_BREAKS {
                if lane.warn.ready(now) {
                    tracing::warn!(target: "owncord_voice", ?direction, "audio stream keeps stopping; using another device");
                }
                lane.refused.push(device);
                lane.broke_on = None;
                lane.breaks.clear();
                lane.retry_at = None;
            } else {
                if lane.warn.ready(now) {
                    tracing::info!(target: "owncord_voice", ?direction, breaks, "audio stream stopped; reopening");
                }
                lane.retry_at = Some(now + break_delay(breaks));
            }
            broke = true;
        }
        if broke {
            self.refresh();
        }
    }

    /// Logs glitches (at most once a minute per direction) and reports a
    /// failed direction working once its stream has run for [`SETTLE`].
    fn watch(&mut self, now: Instant) {
        let call = self.wanted.call;
        for direction in [Direction::Input, Direction::Output] {
            let lane = self.lane(direction);
            let Some(open) = lane.open.as_mut() else {
                continue;
            };
            let glitches = open.health.glitches();
            if glitches > open.glitches && lane.glitch_note.ready(now) {
                tracing::info!(
                    target: "owncord_voice",
                    ?direction,
                    glitches = glitches - open.glitches,
                    "audio stream glitches"
                );
                open.glitches = glitches;
            }
            let ran = now.duration_since(open.since);
            if ran >= BREAK_WINDOW {
                lane.breaks.clear();
            }
            if ran >= SETTLE && std::mem::take(&mut lane.reported) {
                self.shared
                    .report(call, kind_of(direction), DeviceStatus::Working);
            }
        }
    }

    /// Tells the engine once that `direction` has no working device.
    fn report_failed(&mut self, direction: Direction) {
        let status = match direction {
            Direction::Input if self.inputs.is_empty() => DeviceStatus::Missing,
            Direction::Output if self.outputs.is_empty() => DeviceStatus::Missing,
            _ => DeviceStatus::Failed,
        };
        let call = self.wanted.call;
        let lane = self.lane(direction);
        lane.left = None;
        if !std::mem::replace(&mut lane.reported, true) {
            self.shared.report(call, kind_of(direction), status);
        }
    }

    /// Takes note that `direction` now plays on `device`, and tells the
    /// engine when that is not the user's doing: the device before went
    /// away or was given up and this one was not chosen, or the chosen one
    /// does not open (said once).
    /// A lane that had failed is reported working instead, later.
    fn opened_on(&mut self, direction: Direction, device: &DeviceId) {
        let usable = |lane: &Lane, listed: &[DeviceInfo], d: &DeviceId| {
            listed.iter().any(|l| l.id == *d) && !lane.refused.contains(d)
        };
        let (selected, listed, lane) = match direction {
            Direction::Input => (&self.wanted.selection.input, &self.inputs, &mut self.input),
            Direction::Output => (
                &self.wanted.selection.output,
                &self.outputs,
                &mut self.output,
            ),
        };
        let gone = lane.left.take().is_some_and(|d| {
            d != *device && selected.as_ref() != Some(device) && !usable(lane, listed, &d)
        });
        let passed_over = selected
            .clone()
            .filter(|s| s != device && lane.refused.contains(s));
        let news = passed_over.is_some() && passed_over != lane.passed_over;
        lane.passed_over = passed_over;
        if (gone || news) && !lane.reported {
            self.shared
                .report(self.wanted.call, kind_of(direction), DeviceStatus::Switched);
        }
    }

    /// Opens `direction` on the device it should be on, then on the next
    /// usable one while opening fails; each device that fails is refused.
    /// Stops at the device already playing for the lane. With nothing
    /// playing, refusals lapse after [`REFUSE_EXPIRY`].
    /// Capture closes the old stream first (two would both send); playout
    /// opens the new one first, so a device that fails to open leaves sound
    /// playing. Waits out a reopen delay; reports once when nothing opens.
    fn open(&mut self, direction: Direction, now: Instant) {
        let lane = self.lane(direction);
        if lane.retry_at.is_some_and(|at| now < at) {
            return;
        }
        lane.retry_at = None;
        // Nothing plays for this lane: refusals lapse after a while, so a
        // device that was only briefly unavailable is used again.
        if lane.open.is_none() && lane.expire_at.is_some_and(|at| now >= at) {
            lane.expire_at = None;
            lane.refused.clear();
            if lane.warn.ready(now) {
                tracing::info!(target: "owncord_voice", ?direction, "trying audio devices again");
            }
        }
        if direction == Direction::Input {
            lane.open = None;
        }
        while let Some((device, fell_back)) = self.target(direction) {
            // Already playing there: keep that stream.
            if self
                .lane(direction)
                .open
                .as_ref()
                .is_some_and(|o| o.device == device)
            {
                self.opened_on(direction, &device);
                return;
            }
            if fell_back && self.lane(direction).warn.ready(now) {
                tracing::info!(target: "owncord_voice", ?direction, "chosen audio device unavailable; using the default");
            }
            match self.open_on(direction, &device, now) {
                Ok(open) => {
                    let lane = self.lane(direction);
                    lane.open = Some(open);
                    lane.expire_at = None;
                    self.opened_on(direction, &device);
                    return;
                }
                Err(e) => {
                    let lane = self.lane(direction);
                    if lane.warn.ready(now) {
                        tracing::warn!(target: "owncord_voice", ?direction, error = %e, "audio device did not open");
                    }
                    lane.refused.push(device);
                }
            }
        }
        let lane = self.lane(direction);
        if lane.open.is_none() {
            if lane.expire_at.is_none() {
                lane.expire_at = Some(now + REFUSE_EXPIRY);
            }
            self.report_failed(direction);
        }
    }

    fn open_on(
        &mut self,
        direction: Direction,
        device: &DeviceId,
        now: Instant,
    ) -> Result<Open, BackendError> {
        let health = Arc::new(StreamHealth::default());
        let (sender, stream) = match direction {
            Direction::Input => {
                let capture = self.shared.capture.clone();
                let mut sender = None;
                let stream = self.backend.open_input(
                    device,
                    &mut |rate| {
                        // Asked once the host knows the stream's rate; the
                        // sender thread ends if the stream then fails to open.
                        let (s, mut front) = Sender::start(&capture, rate).map_err(BackendError)?;
                        sender = Some(s);
                        let callback: InputCallback = Box::new(move |data, channels| {
                            front.on_input(data, channels);
                        });
                        Ok(callback)
                    },
                    health.clone(),
                )?;
                (sender, stream)
            }
            Direction::Output => {
                let mixer = self.shared.mixer.clone();
                let stream = self.backend.open_output(
                    device,
                    Box::new(move |out, channels| mixer.render(out, channels)),
                    health.clone(),
                )?;
                (None, stream)
            }
        };
        Ok(Open {
            device: device.clone(),
            health,
            since: now,
            glitches: 0,
            sender,
            stream: Some(stream),
        })
    }
}
