//! A recording from the microphone, for a voice message (UI-102): its own
//! input stream on its own thread, apart from any call. The frames pass the
//! same path as a call's ([`super::super::capture`], [`super::super::process`]), without
//! the voice gate and push-to-talk: a recording keeps every pause.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use owncord_voice_api::{AudioProcessing, DeviceId, Sensitivity};
use rtrb::RingBuffer;
use tokio::sync::mpsc;

use super::super::backend::{Backend, BackendError, Direction, InputCallback, StreamHealth};
use super::super::capture::{CaptureShared, FrameSink, Sender, StageFactory};
use super::super::frames::FRAME;
use super::super::host::with_shared_host;
use super::super::process::Processor;
use super::super::processing::Processing;

/// How often the recording thread checks the stream's health.
const HEALTH_EVERY: Duration = Duration::from_millis(100);

/// Takes each 10 ms of mono 48 kHz sound, on the thread that processed it.
pub type RecordedFrames = Box<dyn FnMut(&[i16; FRAME]) + Send + 'static>;

/// How far a recording's microphone is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RecordingState {
    /// It opens.
    Opening,
    /// It runs.
    Open,
    /// The system lists no microphone.
    Missing,
    /// It did not open.
    Failed,
    /// It stopped while it ran.
    Lost,
}

/// An open microphone; dropping it closes the device on its own thread. A
/// frame or two may still come after that.
#[derive(Debug)]
pub struct Recording {
    state: Arc<AtomicU8>,
    _stop: SyncSender<()>,
}

impl Recording {
    /// Opens `chosen`, or the default microphone when it is `None` or gone,
    /// and hands its sound to `frames`. Returns at once; how it went is in
    /// [`Self::state`].
    #[must_use]
    pub fn start(
        chosen: Option<DeviceId>,
        processing: AudioProcessing,
        frames: RecordedFrames,
    ) -> Self {
        let state = Arc::new(AtomicU8::new(RecordingState::Opening as u8));
        let (stop, stopped) = sync_channel(1);
        let flag = Arc::clone(&state);
        let spawned = std::thread::Builder::new()
            .name("oc-record".into())
            .spawn(move || {
                let stage: StageFactory = Arc::new(|p| Box::new(Processor::new(p.clone())));
                let shared = shared(stage, processing, frames);
                with_shared_host(|host| record_on(host, chosen, &shared, &flag, &stopped));
            });
        if let Err(e) = spawned {
            tracing::warn!(target: "owncord_voice", error = %e, "recording thread did not start");
            set(&state, RecordingState::Failed);
        }
        Self { state, _stop: stop }
    }

    /// How far the microphone is.
    #[must_use]
    pub fn state(&self) -> RecordingState {
        read(&self.state)
    }
}

fn set(state: &AtomicU8, to: RecordingState) {
    state.store(to as u8, Ordering::Release);
}

fn read(state: &AtomicU8) -> RecordingState {
    let now = state.load(Ordering::Acquire);
    [
        RecordingState::Opening,
        RecordingState::Open,
        RecordingState::Missing,
        RecordingState::Failed,
    ]
    .into_iter()
    .find(|s| *s as u8 == now)
    .unwrap_or(RecordingState::Lost)
}

/// Where the processed frames go. Only the sender thread takes the lock.
struct Taker(Mutex<RecordedFrames>);

impl FrameSink for Taker {
    fn capture(&self, frame: &[i16; FRAME]) {
        (self.0.lock().unwrap_or_else(PoisonError::into_inner))(frame);
    }
}

/// The capture path of one recording: always sending, no gate, and nobody
/// listening for a verdict.
fn shared(
    stage: StageFactory,
    processing: AudioProcessing,
    frames: RecordedFrames,
) -> Arc<CaptureShared> {
    let (_, nothing_played) = RingBuffer::new(1);
    let steps = Processing::new(nothing_played);
    steps.set(AudioProcessing {
        sensitivity: Sensitivity::Manual(100),
        // There is no played sound to take out.
        echo_cancellation: false,
        ..processing
    });
    let (events, _) = mpsc::channel(1);
    let shared = CaptureShared::new(events, stage, Arc::new(steps));
    shared.set_sink(Some(Arc::new(Taker(Mutex::new(frames)))));
    Arc::new(shared)
}

/// Records until the other end of `stopped` is gone or the stream ends.
fn record_on(
    host: &mut dyn Backend,
    chosen: Option<DeviceId>,
    shared: &Arc<CaptureShared>,
    state: &AtomicU8,
    stopped: &Receiver<()>,
) {
    let devices = match host.list(Direction::Input) {
        Ok(devices) => devices,
        Err(e) => {
            tracing::warn!(target: "owncord_voice", error = %e, "recording: no device list");
            return set(state, RecordingState::Failed);
        }
    };
    let Some(default) = devices.first() else {
        return set(state, RecordingState::Missing);
    };
    let device = chosen
        .and_then(|id| devices.iter().find(|d| d.id == id))
        .unwrap_or(default);
    // Given up while the devices were listed: the microphone stays closed.
    if stopped.try_recv() == Err(std::sync::mpsc::TryRecvError::Disconnected) {
        return;
    }
    let health = Arc::new(StreamHealth::default());
    let mut sender = None;
    let stream = host.open_input(
        &device.id,
        &mut |rate| {
            let (s, mut front) = Sender::start(shared, rate).map_err(BackendError)?;
            sender = Some(s);
            let callback: InputCallback = Box::new(move |data, channels| {
                front.on_input(data, channels);
            });
            Ok(callback)
        },
        Arc::clone(&health),
    );
    let stream = match stream {
        Ok(stream) => stream,
        Err(e) => {
            tracing::warn!(target: "owncord_voice", error = %e, "recording: did not open");
            return set(state, RecordingState::Failed);
        }
    };
    set(state, RecordingState::Open);
    while stopped.recv_timeout(HEALTH_EVERY) == Err(RecvTimeoutError::Timeout) {
        if health.failed() || sender.as_ref().is_none_or(Sender::ended) {
            set(state, RecordingState::Lost);
            break;
        }
    }
    // The device first: its callback feeds the sender's thread.
    drop(stream);
    drop(sender);
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use owncord_voice_api::{DeviceInfo, DeviceKind};

    use super::super::super::backend::{Fault, InputFactory, OpenStream, OutputCallback};
    use super::super::super::capture::PassThrough;
    use super::*;

    /// Inputs that call back twice with 10 ms of stereo when opened.
    #[derive(Default)]
    struct Host {
        inputs: Vec<&'static str>,
        breaks: bool,
        refuses: bool,
        opened: Vec<String>,
        closed: Arc<AtomicUsize>,
    }

    struct Closes(Arc<AtomicUsize>);

    impl Drop for Closes {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Release);
        }
    }

    impl Backend for Host {
        fn list(&mut self, _: Direction) -> Result<Vec<DeviceInfo>, BackendError> {
            Ok((self.inputs.iter().enumerate())
                .map(|(n, id)| DeviceInfo {
                    id: DeviceId(Arc::from(*id)),
                    kind: DeviceKind::AudioInput,
                    name: Arc::from(*id),
                    is_default: n == 0,
                })
                .collect())
        }

        fn open_input(
            &mut self,
            id: &DeviceId,
            data: InputFactory<'_>,
            health: Arc<StreamHealth>,
        ) -> Result<OpenStream, BackendError> {
            self.opened.push(id.0.to_string());
            if self.refuses {
                return Err(BackendError("busy".into()));
            }
            let mut callback = data(48_000)?;
            callback(&[0.5; FRAME * 2], 2);
            callback(&[0.25; FRAME * 2], 2);
            if self.breaks {
                health.report(Fault::Fatal);
            }
            Ok(Box::new((callback, Closes(Arc::clone(&self.closed)))))
        }

        fn open_output(
            &mut self,
            _: &DeviceId,
            _: OutputCallback,
            _: Arc<StreamHealth>,
        ) -> Result<OpenStream, BackendError> {
            Err(BackendError("no output here".into()))
        }
    }

    /// Records from `host` until `frames` came, then stops; the last state
    /// and the first sample of each frame.
    fn record(host: &mut Host, chosen: Option<&str>, frames: usize) -> (RecordingState, Vec<i16>) {
        let (heard_tx, heard) = sync_channel(8);
        let take: RecordedFrames = Box::new(move |f| {
            let _ = heard_tx.try_send(f[0]);
        });
        let stage: StageFactory = Arc::new(|_| Box::new(PassThrough));
        let shared = shared(stage, AudioProcessing::default(), take);
        let state = AtomicU8::new(RecordingState::Opening as u8);
        let (stop, stopped) = sync_channel::<()>(1);
        let chosen = chosen.map(|id| DeviceId(Arc::from(id)));
        let (shared, flag) = (&shared, &state);
        let got = std::thread::scope(|s| {
            let run = s.spawn(move || record_on(host, chosen, shared, flag, &stopped));
            let wait = Duration::from_secs(10);
            let got: Vec<i16> = (0..frames)
                .map(|_| heard.recv_timeout(wait).expect("a frame"))
                .collect();
            if frames > 0 {
                drop(stop);
            }
            run.join().expect("the recording ends");
            got
        });
        (read(&state), got)
    }

    #[test]
    fn the_sound_of_the_chosen_microphone_comes_whole_and_the_device_closes() {
        let mut host = Host {
            inputs: vec!["default", "headset"],
            ..Host::default()
        };
        let (state, got) = record(&mut host, Some("headset"), 2);
        assert_eq!(state, RecordingState::Open);
        assert_eq!(got, [16_384, 8_192], "mono, in order");
        record(&mut host, Some("unplugged"), 2);
        assert_eq!(host.opened, ["headset", "default"]);
        assert_eq!(host.closed.load(Ordering::Acquire), 2);
    }

    #[test]
    fn a_microphone_that_is_missing_refuses_or_breaks_ends_the_recording() {
        let mut host = Host::default();
        assert_eq!(record(&mut host, None, 0).0, RecordingState::Missing);
        host.inputs = vec!["default"];
        host.refuses = true;
        assert_eq!(record(&mut host, None, 0).0, RecordingState::Failed);
        (host.refuses, host.breaks) = (false, true);
        assert_eq!(record(&mut host, None, 0).0, RecordingState::Lost);
        assert_eq!(host.closed.load(Ordering::Acquire), 1);
    }

    #[test]
    fn a_recording_given_up_early_leaves_the_microphone_alone() {
        let mut host = Host {
            inputs: vec!["default"],
            ..Host::default()
        };
        let stage: StageFactory = Arc::new(|_| Box::new(PassThrough));
        let shared = shared(stage, AudioProcessing::default(), Box::new(|_| {}));
        let state = AtomicU8::new(RecordingState::Opening as u8);
        let (stop, stopped) = sync_channel::<()>(1);
        drop(stop);
        record_on(&mut host, None, &shared, &state, &stopped);
        assert!(host.opened.is_empty());
    }
}
