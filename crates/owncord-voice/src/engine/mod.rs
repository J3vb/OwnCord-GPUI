//! The LiveKit voice engine (section 9, D-56).
//!
//! One task owns every piece of call state: directives reach it through a
//! bounded queue, room joins and closes run as futures in a task set it
//! owns, and the E2EE machine is driven from it. Nothing is shared under a
//! lock with that task.

mod format;
mod ring;
mod speakers;
mod task;
#[cfg(test)]
mod tests;
mod video;

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use owncord_proto::SessionId;
use owncord_transport::ServerAddr;
use owncord_voice_api::{
    DeviceInfo, EngineBusy, MicLevel, SoundApp, SoundShareProblem, TalkGate, VOICE_QUEUE_CAPACITY,
    VideoViews, VoiceDirective, VoiceEngine, VoiceOutputReceiver, output_channel, video_channel,
};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::app_sound::{AppSounds, problem};
use crate::audio::AudioIo;
use crate::camera::Cameras;
use crate::room::{LiveKitConnector, RoomConnector};

use task::{Devices, EngineTask};

/// The server each session is signed in to: a token's URL is resolved
/// against it and must stay on its host (TLS-7).
pub trait SessionServers: fmt::Debug + Send + Sync + 'static {
    /// The server of `session`; `None` once the session is gone.
    fn server(&self, session: SessionId) -> Option<ServerAddr>;
}

/// The voice engine over LiveKit. libwebrtc starts with the first join,
/// never at construction.
pub struct LiveKitEngine {
    directives: mpsc::Sender<VoiceDirective>,
    audio: Arc<dyn AudioIo>,
    cameras: Arc<dyn Cameras>,
    sounds: Arc<dyn AppSounds>,
    video: VideoViews,
    stop: CancellationToken,
    task: Mutex<Option<JoinHandle<()>>>,
    done: watch::Receiver<()>,
}

impl fmt::Debug for LiveKitEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveKitEngine")
            .field("stopped", &self.stop.is_cancelled())
            .finish_non_exhaustive()
    }
}

impl LiveKitEngine {
    /// Starts the engine task on `runtime`, for `owncord-app`. Signalling
    /// goes through the clients `owncord_transport::register_livekit_clients`
    /// registered; a join is refused while they are not in place.
    pub fn start(
        runtime: &tokio::runtime::Handle,
        servers: Arc<dyn SessionServers>,
        audio: Arc<dyn AudioIo>,
        cameras: Arc<dyn Cameras>,
        sounds: Arc<dyn AppSounds>,
    ) -> (Arc<dyn VoiceEngine>, VoiceOutputReceiver) {
        let connector = Arc::new(LiveKitConnector);
        let (engine, outputs) =
            Self::with_connector(runtime, connector, servers, audio, cameras, sounds);
        (engine, outputs)
    }

    pub(crate) fn with_connector(
        runtime: &tokio::runtime::Handle,
        connector: Arc<dyn RoomConnector>,
        servers: Arc<dyn SessionServers>,
        audio: Arc<dyn AudioIo>,
        cameras: Arc<dyn Cameras>,
        sounds: Arc<dyn AppSounds>,
    ) -> (Arc<Self>, VoiceOutputReceiver) {
        let (outputs, receiver) = output_channel();
        let (directives, inbox) = mpsc::channel(VOICE_QUEUE_CAPACITY);
        let stop = CancellationToken::new();
        let (done_tx, done) = watch::channel(());
        let (video, stage) = video_channel();
        let task = EngineTask::new(
            outputs,
            connector,
            servers,
            Devices {
                audio: audio.clone(),
                cameras: cameras.clone(),
                sounds: sounds.clone(),
            },
            stage,
            stop.clone(),
        );
        let handle = runtime.spawn(async move {
            task.run(inbox).await;
            drop(done_tx);
        });
        let engine = Arc::new(Self {
            directives,
            audio,
            cameras,
            sounds,
            video,
            stop,
            task: Mutex::new(Some(handle)),
            done,
        });
        (engine, receiver)
    }
}

impl VoiceEngine for LiveKitEngine {
    fn submit(&self, directive: VoiceDirective) -> Result<(), EngineBusy> {
        match self.directives.try_send(directive) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => Err(EngineBusy),
            // Closed: nothing will act on it any more.
            Err(mpsc::error::TrySendError::Closed(_)) => Ok(()),
        }
    }

    fn devices(&self) -> Vec<DeviceInfo> {
        let mut devices = self.audio.listed_devices();
        devices.extend(self.cameras.list());
        devices
    }

    fn sound_apps(&self) -> Result<Vec<SoundApp>, SoundShareProblem> {
        self.sounds.apps().map_err(problem)
    }

    fn video(&self) -> VideoViews {
        self.video.clone()
    }

    fn mic_level(&self) -> Option<MicLevel> {
        self.audio.mic_level()
    }

    fn set_talk(&self, gate: TalkGate) {
        self.audio.set_talk(gate);
    }

    fn close(&self) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>> {
        self.stop.cancel();
        let handle = self
            .task
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let mut done = self.done.clone();
        Box::pin(async move {
            if let Some(handle) = handle {
                let _ = handle.await;
            }
            // Another close took the handle: wait for the task to end.
            while done.changed().await.is_ok() {}
        })
    }
}

impl Drop for LiveKitEngine {
    /// Stops the task without waiting: it still ends the call and closes
    /// the room on its own (never aborted, so no room is left joined).
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
