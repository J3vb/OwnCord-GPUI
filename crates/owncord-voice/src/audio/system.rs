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
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use owncord_proto::UserId;
use owncord_voice_api::{
    AudioProcessing, DeviceInfo, DeviceKind, DeviceReport, DeviceSelection, DeviceStatus, MicLevel,
    MicPreview, PeerVolume, TalkGate,
};
use tokio::sync::mpsc;

use super::backend::{Backend, BackendFactory};
use super::beside::Beside;
use super::capture::{CaptureShared, FrameSink, StageFactory};
use super::device_thread::{COMMANDS, Cmd, DeviceThread};
use super::hear_self::HearSelf;
use super::host::CpalHost;
use super::mixer::{MixerControl, PeerFeed, PeerKey, SharedMixer, Sound, mixer};
use super::process::Processor;
use super::processing::Processing;
use super::{AUDIO_EVENTS, AudioEvent, AudioIo};

/// How long a fresh device list is waited for, and how often the device
/// thread is checked meanwhile.
const LIST_WAIT: Duration = Duration::from_secs(3);
const LIST_STEP: Duration = Duration::from_millis(100);

pub(super) fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the device thread should do, written by the control side.
#[derive(Debug, Clone, Default)]
pub(super) struct Wanted {
    pub(super) selection: DeviceSelection,
    /// The call that is running: playout open.
    pub(super) call: Option<u64>,
    /// The microphone is published and not muted: capture open.
    pub(super) capture: bool,
    /// What the settings do with the microphone outside a call: capture is
    /// open for it, and playout while the user hears themselves.
    pub(super) preview: MicPreview,
    /// Counts the asks to try the microphones that failed again.
    pub(super) mic_asks: u32,
}

impl Wanted {
    /// Whether any stream may be open.
    pub(super) fn active(&self) -> bool {
        self.call.is_some() || self.preview != MicPreview::Off
    }
}

/// State shared between the control side and the device thread.
pub(super) struct Shared {
    wanted: Mutex<Wanted>,
    /// A device list was asked for since the thread last listed.
    pub(super) refresh: AtomicBool,
    /// Fresh lists asked for, and the last of them answered.
    pub(super) asked: AtomicU64,
    pub(super) served: Mutex<u64>,
    pub(super) listed: Condvar,
    /// A wake is queued and not yet taken.
    pub(super) wake: AtomicBool,
    /// [`AudioIo::mic_opens`].
    pub(super) mic_opens: AtomicU64,
    pub(super) devices: Mutex<Arc<[DeviceInfo]>>,
    pub(super) mixer: Arc<SharedMixer>,
    /// The mixer's control side: the engine's calls and the device thread
    /// (which sends what the command ring had no room for) both use it.
    control: Mutex<MixerControl>,
    pub(super) capture: Arc<CaptureShared>,
    pub(super) hear_self: HearSelf,
    events: mpsc::Sender<AudioEvent>,
}

impl Shared {
    pub(super) fn wanted(&self) -> Wanted {
        self.wanted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(super) fn control(&self) -> MutexGuard<'_, MixerControl> {
        self.control.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells the engine about a device of `call` (`None`: nobody listens);
    /// never waits.
    pub(super) fn report(&self, call: Option<u64>, kind: DeviceKind, status: DeviceStatus) {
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
                mic_opens: AtomicU64::new(0),
                devices: Mutex::new(Arc::from(Vec::new())),
                mixer: Arc::new(shared_mixer),
                control: Mutex::new(control),
                capture: Arc::new(CaptureShared::new(events_tx.clone(), stage, processing)),
                hear_self: HearSelf::default(),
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
            self.shared.hear_self.set_failed(true);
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

    fn mic_opens(&self) -> u64 {
        self.shared.mic_opens.load(Ordering::Relaxed)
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

    fn preview_microphone(&self, what: MicPreview) {
        let in_call = self.shared.wanted().call.is_some();
        // A call has the microphone and the speakers: only the level is
        // left, for when it ends.
        let what = match what {
            MicPreview::Hear if in_call => MicPreview::Level,
            what => what,
        };
        if what != MicPreview::Off && !in_call {
            self.revive();
        }
        if what == MicPreview::Hear {
            self.shared.hear_self.start(&self.shared);
        } else {
            self.shared.hear_self.stop(&self.shared);
        }
        self.update(|w| w.preview = what);
    }

    fn retry_microphone(&self) {
        self.update(|w| w.mic_asks = w.mic_asks.wrapping_add(1));
    }

    fn preview_failed(&self) -> bool {
        self.shared.hear_self.failed()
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
        self.shared.hear_self.stop(&self.shared);
        self.revive();
        self.update(|w| {
            w.call = Some(call);
            if w.preview == MicPreview::Hear {
                w.preview = MicPreview::Level;
            }
        });
    }

    fn end_call(&self) {
        // The engine also ends what ran when it starts over, without a call.
        if self.shared.hear_self.stop(&self.shared) {
            self.shared.hear_self.set_failed(true);
        }
        self.shared.capture.set_sink(None);
        // The mute was the call's; with no sink nothing can be sent.
        self.shared.capture.set_muted(false);
        self.shared.control().reset();
        self.update(|w| {
            w.call = None;
            w.capture = false;
            if w.preview == MicPreview::Hear {
                w.preview = MicPreview::Level;
            }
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
