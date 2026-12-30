//! The engine trait and its output queue (sections 3.3 and 9.2).

use crate::devices::{DeviceInfo, MicLevel, TalkGate};
use crate::directive::VoiceDirective;
use crate::output::VoiceOutput;
use crate::screen::{ScreenPreview, ScreenShareProblem, ScreenSource, ShareableScreen};
use crate::sound::{SoundApp, SoundShareProblem};
use crate::video::{PictureSize, VideoViews, video_channel};
use std::future::Future;
use std::pin::Pin;
use tokio::sync::mpsc;

/// Capacity of both voice queues (section 3.3: bounded 256 each, ordered,
/// lossless).
pub const VOICE_QUEUE_CAPACITY: usize = 256;

/// The engine's directive queue is full. The orchestrator does not drop the
/// directive silently: it rebuilds the call state from a roster snapshot
/// (`VoiceInboundEvent::Resync`) once the engine drains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the voice engine is busy")]
pub struct EngineBusy;

/// The output receiver is gone (the client is shutting down).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the voice output queue is closed")]
pub struct OutputClosed;

/// A voice engine: the LiveKit implementation in `owncord-voice`, or
/// `FakeVoiceEngine` in tests. Only `owncord-app` constructs the
/// real one (D-13); everything else sees `dyn VoiceEngine`.
///
/// An engine is built with a [`VoiceOutputSender`] (its constructor is not
/// part of this trait) and sends every output through it, in order.
pub trait VoiceEngine: Send + Sync + 'static {
    /// Queues one directive without waiting. Directives are applied in the
    /// order they were queued.
    fn submit(&self, directive: VoiceDirective) -> Result<(), EngineBusy>;

    /// The devices the engine can open now (a snapshot; hot-plug changes
    /// arrive as later calls returning a different list).
    fn devices(&self) -> Vec<DeviceInfo>;

    /// Where the screen opens views on the call's pictures; always the same
    /// ones for an engine. An engine without video answers views that stay
    /// empty.
    fn video(&self) -> VideoViews {
        video_channel().0
    }

    /// The apps whose sound can be shared now, those that play first.
    /// Waits for the system, so off the UI thread.
    ///
    /// # Errors
    ///
    /// Why there is no list.
    fn sound_apps(&self) -> Result<Vec<SoundApp>, SoundShareProblem> {
        Err(SoundShareProblem::Unsupported)
    }

    /// The source that opens the system's own dialog, another one each time,
    /// where only that picks what is shared or where it can and is `wanted`;
    /// `None` where [`Self::screens`] lists them.
    fn desktop_picks(&self, _wanted: bool) -> Option<ScreenSource> {
        None
    }

    /// The screens that can be shared now, then the windows from front to
    /// back, without this app's own. Waits for the system, so off the UI
    /// thread.
    ///
    /// # Errors
    ///
    /// Why there is no list.
    fn screens(&self) -> Result<Vec<ShareableScreen>, ScreenShareProblem> {
        Err(ScreenShareProblem::Unsupported)
    }

    /// Hands a small picture of each of `sources` that gives one to `each`,
    /// with its place in the list, as they come. It covers `at_least`, and is
    /// less than twice as large. `each` says whether to go on, and so does
    /// `wanted` between two pictures. Takes a few hundred milliseconds, so off
    /// the UI thread.
    ///
    /// # Errors
    ///
    /// When this system gives no pictures at all.
    fn screen_previews(
        &self,
        _sources: &[ScreenSource],
        _at_least: PictureSize,
        _each: &mut dyn FnMut(usize, ScreenPreview) -> bool,
        _wanted: &dyn Fn() -> bool,
    ) -> Result<(), ScreenShareProblem> {
        Err(ScreenShareProblem::Unsupported)
    }

    /// Whether the user sees on their screen that small pictures are taken:
    /// then they are not taken again and again.
    fn screen_previews_show(&self) -> bool {
        false
    }

    /// The microphone's level since the last reading; `None` while it is
    /// not open (see [`VoiceDirective::PreviewMicrophone`]). Quick; meant to
    /// be read some twenty times a second.
    fn mic_level(&self) -> Option<MicLevel> {
        None
    }

    /// The user cannot hear themselves
    /// ([`MicPreview::Hear`](crate::MicPreview::Hear)): no device plays, or
    /// none opens. Quick.
    fn mic_preview_failed(&self) -> bool {
        false
    }

    /// Opens or closes the microphone for push-to-talk, now and in later
    /// calls. Takes effect at once and never fails: a release that waited
    /// in a queue, or was refused, would go on sending. Quick; may be called
    /// on any thread.
    fn set_talk(&self, _gate: TalkGate) {}

    /// Leaves any room, closes devices, zeroizes key material, and ends and
    /// **joins** every engine task and SDK callback before the returned
    /// future completes (section 3.6 step 2). Idempotent.
    fn close(&self) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>>;
}

/// The engine's side of the output queue.
#[derive(Debug, Clone)]
pub struct VoiceOutputSender(mpsc::Sender<VoiceOutput>);

/// The client's side of the output queue.
#[derive(Debug)]
pub struct VoiceOutputReceiver(mpsc::Receiver<VoiceOutput>);

/// A bounded output queue of [`VOICE_QUEUE_CAPACITY`].
pub fn output_channel() -> (VoiceOutputSender, VoiceOutputReceiver) {
    let (tx, rx) = mpsc::channel(VOICE_QUEUE_CAPACITY);
    (VoiceOutputSender(tx), VoiceOutputReceiver(rx))
}

impl VoiceOutputSender {
    /// Sends one output, waiting while the queue is full (lossless). Never
    /// call this as a `select!` arm (section 3.4).
    pub async fn send(&self, output: VoiceOutput) -> Result<(), OutputClosed> {
        self.0.send(output).await.map_err(|_| OutputClosed)
    }
}

impl VoiceOutputReceiver {
    /// The next output; `None` once every sender is gone.
    pub async fn recv(&mut self) -> Option<VoiceOutput> {
        self.0.recv().await
    }

    /// The next output if one is ready.
    pub fn try_recv(&mut self) -> Option<VoiceOutput> {
        self.0.try_recv().ok()
    }
}
