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

use owncord_client::platform::APP_ID;
use owncord_client::types::{PinStore, ServerAddr, SessionId};
use owncord_client::{Client, ClientError, ClientTimings, ServerMap};
use owncord_voice::app_sound::SystemSounds;
use owncord_voice::audio::SystemAudio;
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
