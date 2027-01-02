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

use super::super::backend::{
    Backend, BackendError, Direction, InputCallback, OpenStream, StreamHealth,
};
use super::super::capture::{CaptureShared, FrameSink, Sender, StageFactory};
use super::super::frames::FRAME;
use super::super::host::with_shared_host;
use super::super::process::Processor;
use super::super::processing::Processing;
use super::super::reopen::{HEALTH_EVERY, Reopen};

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
    /// The system keeps it away from the app.
    Refused,
    /// It did not open.
    Failed,
    /// It stopped while it ran, and is gone or does not open again.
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
        RecordingState::Refused,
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

/// The open microphone of a recording.
struct Open {
    health: Arc<StreamHealth>,
    // The device first: its callback feeds the sender's thread.
    _stream: OpenStream,
    sender: Option<Sender>,
}

impl Open {
    fn stopped(&self) -> bool {
        self.health.failed() || self.sender.as_ref().is_none_or(Sender::ended)
    }
}

/// Opens `device`; an error is the state it leaves the recording in.
fn open(
    host: &mut dyn Backend,
    device: &DeviceId,
    shared: &Arc<CaptureShared>,
) -> Result<Open, RecordingState> {
    let health = Arc::new(StreamHealth::default());
    let mut sender = None;
    let stream = host.open_input(
        device,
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
    match stream {
        Ok(stream) => Ok(Open {
            health,
            _stream: stream,
            sender,
        }),
        Err(e) => {
            tracing::warn!(target: "owncord_voice", error = %e, "recording: did not open");
            Err(if health.refused() {
                RecordingState::Refused
            } else {
                RecordingState::Failed
            })
        }
    }
}

/// Records until the other end of `stopped` is gone or the microphone is. A
/// stream that stops while its device is still there is opened again, and the
/// recording goes on.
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
        .unwrap_or(default)
        .id
        .clone();
    // Given up while the devices were listed or while the user was asked: the
    // microphone stays closed.
    let mut asking = true;
    while asking {
        asking = host.asking();
        let wait = if asking { HEALTH_EVERY } else { Duration::ZERO };
        if stopped.recv_timeout(wait) == Err(RecvTimeoutError::Disconnected) {
            return;
        }
    }
    let mut mic = match open(host, &device, shared) {
        Ok(mic) => Some(mic),
        Err(why) => return set(state, why),
    };
    set(state, RecordingState::Open);
    let mut reopen = Reopen::new();
    while stopped.recv_timeout(HEALTH_EVERY) == Err(RecvTimeoutError::Timeout) {
        if mic.as_ref().is_some_and(|m| !m.stopped()) {
            continue;
        }
        let go_on = if mic.take().is_some() {
            reopen.after_a_stop()
        } else {
            reopen.go_on()
        };
        // No answer is a sound server that restarts.
        let there =
            (host.list(Direction::Input)).map_or(true, |l| l.iter().any(|d| d.id == device));
        if !(go_on && there) {
            return set(state, RecordingState::Lost);
        }
        mic = open(host, &device, shared).ok();
        if mic.is_some() {
            reopen.opened();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    use owncord_voice_api::{DeviceInfo, DeviceKind};

    use super::super::super::backend::{Fault, InputFactory, OutputCallback};
    use super::super::super::capture::PassThrough;
    use super::super::super::reopen::SETTLED;
    use super::*;

    /// Inputs that call back twice with 10 ms of stereo when opened.
    #[derive(Default)]
    struct Host {
        inputs: Vec<&'static str>,
        breaks: bool,
        refuses: bool,
        /// The system keeps the microphones away.
        denied: bool,
        /// The last stream, for the test to break, and whether its device
        /// goes with it.
        running: Arc<Mutex<Option<Arc<StreamHealth>>>>,
        unplugged: Arc<AtomicBool>,
        opened: Vec<String>,
        closed: Arc<AtomicUsize>,
        /// The user is asked for the microphone once, and meanwhile the
        /// recording is given up.
        given_up_when_asked: Option<SyncSender<()>>,
    }

    struct Closes(Arc<AtomicUsize>);

    impl Drop for Closes {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Release);
        }
    }

    impl Backend for Host {
        fn asking(&mut self) -> bool {
            self.given_up_when_asked.take().is_some()
        }

        fn list(&mut self, _: Direction) -> Result<Vec<DeviceInfo>, BackendError> {
            if self.unplugged.load(Ordering::Acquire) {
                return Ok(Vec::new());
            }
            Ok((self.inputs.iter().enumerate())
                .map(|(n, id)| DeviceInfo {
                    id: DeviceId(Arc::from(*id)),
                    kind: DeviceKind::AudioInput,
                    name: Arc::from(*id),
                    is_default: n == 0,
                    facing: None,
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
            if self.denied {
                health.refuse();
            }
            if self.refuses || self.denied {
                return Err(BackendError("busy".into()));
            }
            let mut callback = data(48_000)?;
            callback(&[0.5; FRAME * 2], 2);
            callback(&[0.25; FRAME * 2], 2);
            if self.breaks {
                health.report(Fault::Fatal);
            }
            *self.running.lock().unwrap() = Some(health);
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
        record_with(host, chosen, frames, |_| {}, frames > 0)
    }

    /// [`record`], with `came` called after each frame; it ends by itself
    /// unless `stops`.
    fn record_with(
        host: &mut Host,
        chosen: Option<&str>,
        frames: usize,
        came: impl Fn(usize),
        stops: bool,
    ) -> (RecordingState, Vec<i16>) {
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
                .map(|n| {
                    let frame = heard.recv_timeout(wait).expect("a frame");
                    came(n + 1);
                    frame
                })
                .collect();
            let stop = (!stops).then_some(stop);
            run.join().expect("the recording ends");
            drop(stop);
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
        host.denied = true;
        assert_eq!(record(&mut host, None, 0).0, RecordingState::Refused);
        (host.denied, host.refuses) = (false, true);
        assert_eq!(record(&mut host, None, 0).0, RecordingState::Failed);
        (host.refuses, host.breaks) = (false, true);
        assert_eq!(record(&mut host, None, 0).0, RecordingState::Lost);
        assert_eq!(host.closed.load(Ordering::Acquire), 1);
    }

    /// Edge case: a stream stops while its microphone is still there, and
    /// later the microphone is unplugged.
    #[test]
    fn a_stream_that_stops_is_opened_again_while_its_microphone_is_there() {
        let mut host = Host {
            inputs: vec!["default", "headset"],
            ..Host::default()
        };
        let (running, unplugged) = (Arc::clone(&host.running), Arc::clone(&host.unplugged));
        let stop = || {
            owncord_testutil::nap(SETTLED);
            running.lock().unwrap().take().unwrap().report(Fault::Fatal);
        };
        let breaks = |n| {
            if n == 2 {
                stop();
            }
        };
        let (state, got) = record_with(&mut host, Some("headset"), 4, breaks, true);
        assert_eq!(state, RecordingState::Open);
        assert_eq!(got, [16_384, 8_192, 16_384, 8_192], "it goes on");
        assert_eq!(host.opened, ["headset", "headset"]);

        let mut gone = Host {
            inputs: vec!["default"],
            running: Arc::clone(&running),
            unplugged: Arc::clone(&unplugged),
            ..Host::default()
        };
        let unplugs = |n| {
            if n == 2 {
                unplugged.store(true, Ordering::Release);
                stop();
            }
        };
        let (state, _) = record_with(&mut gone, None, 2, unplugs, false);
        assert_eq!(state, RecordingState::Lost);
        assert_eq!(gone.opened, ["default"]);
    }

    /// Records from `host`, which ends it by itself.
    fn run(host: &mut Host, stopped: &Receiver<()>) {
        let stage: StageFactory = Arc::new(|_| Box::new(PassThrough));
        let shared = shared(stage, AudioProcessing::default(), Box::new(|_| {}));
        let state = AtomicU8::new(RecordingState::Opening as u8);
        record_on(host, None, &shared, &state, stopped);
    }

    #[test]
    fn a_recording_given_up_early_leaves_the_microphone_alone() {
        let mut host = Host {
            inputs: vec!["default"],
            ..Host::default()
        };
        let (stop, stopped) = sync_channel::<()>(1);
        drop(stop);
        run(&mut host, &stopped);
        assert!(host.opened.is_empty());
    }

    #[test]
    fn a_recording_given_up_while_the_user_is_asked_leaves_it_alone_too() {
        let (stop, stopped) = sync_channel::<()>(1);
        let mut host = Host {
            inputs: vec!["default"],
            // So that a microphone that is opened after all ends the test.
            refuses: true,
            given_up_when_asked: Some(stop),
            ..Host::default()
        };
        run(&mut host, &stopped);
        assert!(host.opened.is_empty());
    }
}
