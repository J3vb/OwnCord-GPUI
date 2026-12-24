//! The voice engine the app runs (section 9, D-59): `LiveKitEngine` over
//! the system audio devices, resolving each call's URL against the server
//! of its session, with LiveKit signalling through the app's certificate
//! pins.
//!
//! Nothing here starts media: building the engine spawns its task only,
//! `SystemAudio::new` opens no device and starts no thread, and the
//! signalling registration sets two process-wide client slots. libwebrtc
//! starts with the first `Room::connect` and the device thread with the
//! first call or device list (section 9.2).

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use owncord_client::connection_test::{MicrophoneFound, MicrophoneProbe};
use owncord_client::platform::APP_ID;
use owncord_client::recorder::{MicFault, MicInput, MicState, MicStream, Sound};
use owncord_client::types::{DeviceId, PinStore, ServerAddr, SessionId};
use owncord_client::{Client, ClientError, ClientTimings, ServerMap, SettingsStore};
use owncord_voice::app_sound::SystemSounds;
use owncord_voice::audio::{
    FRAME, MicProbe, Recording, RecordingState, SystemAudio, probe_microphone,
};
use owncord_voice::camera::SystemCameras;
use owncord_voice::screen::SystemScreens;
use owncord_voice::{Devices, LiveKitEngine, SessionServers};

/// The client's [`ServerMap`] as the engine reads it.
#[derive(Debug)]
pub struct EngineServers(pub Arc<ServerMap>);

impl SessionServers for EngineServers {
    fn server(&self, session: SessionId) -> Option<ServerAddr> {
        self.0.server(session)
    }
}

/// Registers the LiveKit signalling clients over `pins` (once per process,
/// before any join), builds the engine and starts the client over it on
/// the current runtime; the client keeps each session's server in the map
/// the engine reads. When another client was registered first, every join
/// is refused by the engine and this is logged; the app runs on without
/// voice.
///
/// # Errors
///
/// As [`Client::start`].
pub fn start_client(
    pins: Arc<PinStore>,
    wake: impl Fn() + Send + Sync + 'static,
) -> Result<Client, ClientError> {
    let runtime = tokio::runtime::Handle::try_current().map_err(|_| ClientError::NoRuntime)?;
    if !owncord_client::register_voice_signalling(pins) {
        tracing::warn!("LiveKit signalling clients are not ours; voice calls will be refused");
    }
    owncord_voice::screen::name_app(APP_ID);
    let servers = ServerMap::new();
    let (engine, outputs) = LiveKitEngine::start(
        &runtime,
        Arc::new(EngineServers(Arc::clone(&servers))),
        Devices {
            audio: SystemAudio::new(),
            cameras: Arc::new(SystemCameras::default()),
            screens: Arc::new(SystemScreens),
            sounds: Arc::new(SystemSounds),
        },
    );
    Client::start_with_servers(engine, outputs, ClientTimings::default(), servers, wake)
}

/// The app's sounds (D-231) through the voice crate's sound player.
#[derive(Debug, Default)]
pub struct SoundDevice(owncord_voice::audio::SoundOutput);

impl owncord_client::sounds::SoundOut for SoundDevice {
    fn play(&self, playback: owncord_client::sounds::Playback, device: &str) -> u64 {
        let device = (!device.is_empty()).then(|| DeviceId(Arc::from(device)));
        self.0.play(Box::new(move || playback.render()), device)
    }

    fn stop(&self, id: u64) {
        self.0.stop(id);
    }
}

/// Audio clips in messages (D-156) play on the default output through the
/// voice crate's clip stream, apart from any call.
#[derive(Debug, Default, Clone, Copy)]
pub struct ClipDevice;

struct ClipStream(owncord_voice::audio::ClipOutput);

impl owncord_client::clips::AudioStream for ClipStream {
    fn failed(&self) -> bool {
        self.0.failed()
    }
}

impl owncord_client::clips::AudioOut for ClipDevice {
    fn start(
        &self,
        fill: owncord_client::clips::Fill,
    ) -> Box<dyn owncord_client::clips::AudioStream> {
        Box::new(ClipStream(owncord_voice::audio::ClipOutput::start(fill)))
    }
}

/// The microphone check of the connection test, through the voice crate.
#[derive(Debug, Default, Clone, Copy)]
pub struct Microphone;

impl MicrophoneProbe for Microphone {
    fn probe(&self, chosen: Option<&DeviceId>, stop: &AtomicBool) -> MicrophoneFound {
        match probe_microphone(chosen, stop) {
            MicProbe::Heard { default_instead } => MicrophoneFound::Heard { default_instead },
            MicProbe::Silent => MicrophoneFound::Silent,
            MicProbe::Missing => MicrophoneFound::Missing,
            MicProbe::Failed => MicrophoneFound::Failed,
            MicProbe::Refused => MicrophoneFound::Refused,
        }
    }
}

/// The microphone voice messages are recorded with (UI-102): the one of the
/// voice settings, with their noise and echo filters.
#[derive(Debug)]
pub struct MessageMicrophone(pub Arc<SettingsStore>);

struct MessageStream(Recording);

impl MicStream for MessageStream {
    fn state(&self) -> MicState {
        match self.0.state() {
            RecordingState::Opening => MicState::Opening,
            RecordingState::Open => MicState::Open,
            RecordingState::Missing => MicState::Failed(MicFault::Missing),
            RecordingState::Refused => MicState::Failed(MicFault::Refused),
            RecordingState::Failed => MicState::Failed(MicFault::NotOpened),
            RecordingState::Lost => MicState::Failed(MicFault::Lost),
        }
    }
}

impl MicInput for MessageMicrophone {
    fn open(&self, mut sound: Sound) -> Box<dyn MicStream> {
        let processing = *self.0.subscribe_processing().borrow();
        let input = self.0.voice().input;
        let frames = Box::new(move |f: &[i16; FRAME]| sound(f));
        Box::new(MessageStream(Recording::start(input, processing, frames)))
    }
}
