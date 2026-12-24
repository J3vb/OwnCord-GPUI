//! Capture: the input callback mixes device audio to mono onto a wait-free
//! ring at the device's rate; a sender thread takes it off the ring,
//! converts it to whole 10 ms 48 kHz frames (`resample.rs`), runs the
//! processing hook and hands each frame to the published track.
//!
//! The framing and mono mix-down follow J3vb/OwnCord
//! `Client/src-tauri/src/native_voice/capture.rs` (AGPL-3.0). Unlike the
//! current client, the device callback does not call into libwebrtc: it
//! only writes the ring (section 3.1), and the sender thread does the rest.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{JoinHandle, Thread};
use std::time::{Duration, Instant};

use rtrb::{Consumer, Producer, RingBuffer};
use tokio::sync::mpsc;

use super::AudioEvent;
use super::frames::FRAME;
use super::processing::Processing;
use super::resample::ToFrames;

/// Where captured frames go: the published microphone track's source.
pub trait FrameSink: Send + Sync + 'static {
    /// Takes one 10 ms mono 48 kHz frame. Quick; never waits.
    fn capture(&self, frame: &[i16; FRAME]);
}

/// The processing hook every captured frame passes before it is sent:
/// [`super::process::Processor`] outside tests (section 9.5). Runs
/// on the sender thread, never in the device callback.
pub trait CaptureStage: Send + 'static {
    /// Processes `frame` in place. Returns the voice gate's verdict on it
    /// (`None`: no gate runs, so this client has no speaking verdict of
    /// its own).
    fn process(&mut self, frame: &mut [i16; FRAME]) -> Option<bool>;

    /// Sending starts with the next frame: what the stage still holds of
    /// earlier ones is dropped.
    fn sending_starts(&mut self) {}
}

/// No processing and no gate: the frame goes out as captured.
#[cfg(test)]
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct PassThrough;

#[cfg(test)]
impl CaptureStage for PassThrough {
    fn process(&mut self, _frame: &mut [i16; FRAME]) -> Option<bool> {
        None
    }
}

/// Builds the processing hook for each capture stream.
pub(crate) type StageFactory = Arc<dyn Fn(&Arc<Processing>) -> Box<dyn CaptureStage> + Send + Sync>;

/// What the control side and the sender threads share: where frames go,
/// and whether they may go at all.
pub(crate) struct CaptureShared {
    sink: Mutex<Option<Arc<dyn FrameSink>>>,
    /// A mute on its way: no frame is sent from the moment it is set,
    /// before the stream is closed.
    muted: AtomicBool,
    /// Counts the unmutes.
    unmutes: AtomicU64,
    events: mpsc::Sender<AudioEvent>,
    stage: StageFactory,
    pub(crate) processing: Arc<Processing>,
    /// Device-rate samples dropped because the sender thread fell behind.
    pub(crate) dropped: AtomicU64,
}

impl CaptureShared {
    pub(crate) fn new(
        events: mpsc::Sender<AudioEvent>,
        stage: StageFactory,
        processing: Arc<Processing>,
    ) -> Self {
        Self {
            sink: Mutex::new(None),
            muted: AtomicBool::new(false),
            unmutes: AtomicU64::new(0),
            events,
            stage,
            processing,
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
        if !muted && self.muted() {
            self.unmutes.fetch_add(1, Ordering::Release);
        }
        self.muted.store(muted, Ordering::Release);
    }

    fn muted(&self) -> bool {
        self.muted.load(Ordering::Acquire)
    }

    /// Reports a verdict; `false` when the queue had no room for it.
    fn report(&self, verdict: Option<bool>) -> bool {
        self.events.try_send(AudioEvent::Ring(verdict)).is_ok()
    }
}

/// The input callback's state: the ring of device-rate mono samples and
/// the thread to wake.
pub(crate) struct CaptureFront {
    ring: Producer<f32>,
    sender: Thread,
    shared: Arc<CaptureShared>,
}

impl CaptureFront {
    /// One device callback: `data` interleaved, `channels` wide. Mixed to
    /// mono and queued at the device's rate; no allocation, no lock. What
    /// does not fit (the sender fell behind) is dropped and counted.
    pub(crate) fn on_input(&mut self, data: &[f32], channels: usize) {
        // Muted samples are never queued: a sender still draining after
        // the unmute would send them (G-382).
        if self.shared.muted() {
            return;
        }
        let width = channels.max(1);
        #[expect(
            clippy::cast_precision_loss,
            reason = "a channel count is far below f32's exact range"
        )]
        let scale = 1.0 / width as f32;
        let frames = data.len() / width;
        let fits = frames.min(self.ring.slots());
        if let Ok(chunk) = self.ring.write_chunk_uninit(fits) {
            chunk.fill_from_iter(
                data.chunks_exact(width)
                    .map(|f| f.iter().sum::<f32>() * scale),
            );
        }
        if fits < frames {
            self.shared
                .dropped
                .fetch_add((frames - fits) as u64, Ordering::Relaxed);
        }
        if fits > 0 {
            self.sender.unpark();
        }
    }
}

/// The thread that sends one capture stream's frames.
pub(crate) struct Sender {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// How long the sender sleeps when no frame woke it (a stalled device).
const IDLE: Duration = Duration::from_millis(50);

/// Samples the sender was too slow for are logged this often at most.
const DROPPED_LOG_EVERY: Duration = Duration::from_secs(60);

impl Sender {
    /// Starts a sender thread for a device running at `rate` Hz and returns
    /// it with the callback state that feeds it. The thread converts the
    /// device's rate to 48 kHz frames.
    pub(crate) fn start(
        shared: &Arc<CaptureShared>,
        rate: u32,
    ) -> Result<(Self, CaptureFront), String> {
        let frames = ToFrames::new(rate)?;
        // 100 ms at the device's rate, and never less than a few blocks.
        let capacity = (usize::try_from(rate).unwrap_or(usize::MAX) / 10).max(frames.block() * 4);
        let (producer, consumer) = RingBuffer::new(capacity);
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new()
            .name("oc-audio-send".into())
            .spawn({
                let (shared, stop) = (shared.clone(), stop.clone());
                move || send_loop(consumer, frames, &shared, &stop)
            })
            .map_err(|e| e.to_string())?;
        let front = CaptureFront {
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

impl Sender {
    /// The thread is gone: nothing takes the microphone's frames.
    pub(crate) fn ended(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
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

fn send_loop(
    mut ring: Consumer<f32>,
    mut frames: ToFrames,
    shared: &CaptureShared,
    stop: &AtomicBool,
) {
    let mut stage = (shared.stage)(&shared.processing);
    let mut work = [0_i16; FRAME];
    // The verdict the engine was last told; `None` before the first, as the
    // last report of the stream before may not have reached it.
    let mut told: Option<Option<bool>> = None;
    // The unmute the sending began after; `None` while nothing is sent. A
    // mute shorter than the frames it stopped shows only there.
    let mut sending: Option<u64> = None;
    let mut dropped_logged = shared.dropped.load(Ordering::Relaxed);
    let mut logged_at: Option<Instant> = None;
    loop {
        let dropped = shared.dropped.load(Ordering::Relaxed);
        if dropped > dropped_logged && logged_at.is_none_or(|at| at.elapsed() >= DROPPED_LOG_EVERY)
        {
            tracing::warn!(
                samples = dropped - dropped_logged,
                "microphone samples lost: processing fell behind"
            );
            dropped_logged = dropped;
            logged_at = Some(Instant::now());
        }
        frames.drain(&mut ring, |frame| {
            work.copy_from_slice(frame);
            let sends = (!shared.muted() && shared.has_sink())
                .then(|| shared.unmutes.load(Ordering::Acquire));
            if sends.is_some() && sends != sending {
                stage.sending_starts();
            }
            sending = sends;
            let verdict = stage.process(&mut work);
            // A report the queue had no room for is sent again on the next
            // frame.
            if told != Some(verdict) && shared.report(verdict) {
                told = Some(verdict);
            }
            // A stopped sender's last drain sends nothing: the sink may
            // already belong to the next stream or call.
            if sending.is_some()
                && !shared.muted()
                && !stop.load(Ordering::Acquire)
                && let Some(sink) = shared.sink()
            {
                sink.capture(&work);
            }
        });
        if stop.load(Ordering::Acquire) {
            break;
        }
        std::thread::park_timeout(IDLE);
    }
    if told.flatten().is_some() {
        shared.report(None);
    }
}
