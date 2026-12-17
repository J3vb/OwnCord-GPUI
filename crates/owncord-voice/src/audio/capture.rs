//! Capture: the input callback turns device audio into whole 10 ms mono
//! frames on a wait-free ring; a sender thread takes them off the ring, runs
//! the processing hook and hands each frame to the published track.
//!
//! The framing and mono mix-down follow J3vb/OwnCord
//! `Client/src-tauri/src/native_voice/capture.rs` (AGPL-3.0). Unlike the
//! current client, the device callback does not call into libwebrtc: it
//! only writes the ring (section 3.1), and the sender thread does the rest.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{JoinHandle, Thread};
use std::time::Duration;

use rtrb::{Consumer, Producer, RingBuffer};
use tokio::sync::mpsc;

use super::AudioEvent;
use super::frames::{CAPTURE_RING, FRAME, Framer, to_i16};

/// Where captured frames go: the published microphone track's source.
pub trait FrameSink: Send + Sync + 'static {
    /// Takes one 10 ms mono 48 kHz frame. Quick; never waits.
    fn capture(&self, frame: &[i16; FRAME]);
}

/// The processing hook every captured frame passes before it is sent:
/// libwebrtc APM, RNNoise and the voice gate go here (section 9.5). Runs
/// on the sender thread, never in the device callback.
pub trait CaptureStage: Send + 'static {
    /// Processes `frame` in place. Returns the voice gate's verdict on it
    /// (`None`: no gate runs, so this client has no speaking verdict of
    /// its own).
    fn process(&mut self, frame: &mut [i16; FRAME]) -> Option<bool>;
}

/// No processing and no gate: the frame goes out as captured.
#[derive(Debug, Default, Clone, Copy)]
pub struct PassThrough;

impl CaptureStage for PassThrough {
    fn process(&mut self, _frame: &mut [i16; FRAME]) -> Option<bool> {
        None
    }
}

/// Builds the processing hook for each capture stream.
pub type StageFactory = Arc<dyn Fn() -> Box<dyn CaptureStage> + Send + Sync>;

/// What the control side and the sender threads share: where frames go,
/// and whether they may go at all.
pub(crate) struct CaptureShared {
    sink: Mutex<Option<Arc<dyn FrameSink>>>,
    /// A mute on its way: no frame is sent from the moment it is set,
    /// before the stream is closed.
    muted: AtomicBool,
    events: mpsc::Sender<AudioEvent>,
    stage: StageFactory,
    /// Frames dropped because the sender thread fell behind.
    pub(crate) dropped: AtomicU64,
}

impl CaptureShared {
    pub(crate) fn new(events: mpsc::Sender<AudioEvent>, stage: StageFactory) -> Self {
        Self {
            sink: Mutex::new(None),
            muted: AtomicBool::new(false),
            events,
            stage,
            dropped: AtomicU64::new(0),
        }
    }

    pub(crate) fn set_sink(&self, sink: Option<Arc<dyn FrameSink>>) {
        *self.sink.lock().unwrap_or_else(PoisonError::into_inner) = sink;
    }

    pub(crate) fn has_sink(&self) -> bool {
        self.sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    fn sink(&self) -> Option<Arc<dyn FrameSink>> {
        self.sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Release);
    }

    fn muted(&self) -> bool {
        self.muted.load(Ordering::Acquire)
    }

    fn report(&self, verdict: Option<bool>) {
        // A full queue drops the report; the next change is sent again.
        let _ = self.events.try_send(AudioEvent::Ring(verdict));
    }
}

/// The input callback's state: framer, ring and the thread to wake.
pub(crate) struct CaptureFront {
    framer: Framer,
    ring: Producer<i16>,
    sender: Thread,
    shared: Arc<CaptureShared>,
}

impl CaptureFront {
    /// One device callback: `data` interleaved, `channels` wide. Mixed to
    /// mono, framed, queued; no allocation, no lock.
    pub(crate) fn on_input(&mut self, data: &[f32], channels: usize) {
        let width = channels.max(1);
        #[expect(
            clippy::cast_precision_loss,
            reason = "a channel count is far below f32's exact range"
        )]
        let scale = 1.0 / width as f32;
        let mono = data
            .chunks_exact(width)
            .map(|f| to_i16(f.iter().sum::<f32>() * scale));
        let Self {
            framer,
            ring,
            sender,
            shared,
        } = self;
        framer.push(mono, |frame| {
            if ring.push_entire_slice(frame).is_ok() {
                sender.unpark();
            } else {
                shared.dropped.fetch_add(1, Ordering::Relaxed);
            }
        });
    }
}

/// The thread that sends one capture stream's frames.
pub(crate) struct Sender {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// How long the sender sleeps when no frame woke it (a stalled device).
const IDLE: Duration = Duration::from_millis(50);

impl Sender {
    /// Starts a sender thread and returns it with the callback state that
    /// feeds it.
    pub(crate) fn start(shared: &Arc<CaptureShared>) -> std::io::Result<(Self, CaptureFront)> {
        let (producer, consumer) = RingBuffer::new(CAPTURE_RING);
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new()
            .name("oc-audio-send".into())
            .spawn({
                let (shared, stop) = (shared.clone(), stop.clone());
                move || send_loop(consumer, &shared, &stop)
            })?;
        let front = CaptureFront {
            framer: Framer::default(),
            ring: producer,
            sender: thread.thread().clone(),
            shared: shared.clone(),
        };
        Ok((
            Self {
                stop,
                thread: Some(thread),
            },
            front,
        ))
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            drop(thread.join());
        }
    }
}

fn send_loop(mut ring: Consumer<i16>, shared: &CaptureShared, stop: &AtomicBool) {
    let mut stage = (shared.stage)();
    let mut frame = [0_i16; FRAME];
    let mut verdict = None;
    loop {
        while ring.pop_entire_slice(&mut frame).is_ok() {
            let now = stage.process(&mut frame);
            if now != verdict {
                verdict = now;
                shared.report(verdict);
            }
            if !shared.muted()
                && let Some(sink) = shared.sink()
            {
                sink.capture(&frame);
            }
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        std::thread::park_timeout(IDLE);
    }
    if verdict.is_some() {
        shared.report(None);
    }
}
