//! The voice crate's sound devices behind the client's traits: the app's
//! sounds, audio clips, the microphone check and voice message recording.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use owncord_client::SettingsStore;
use owncord_client::connection_test::{MicrophoneFound, MicrophoneProbe};
use owncord_client::recorder::{MicFault, MicInput, MicState, MicStream, Sound};
use owncord_client::types::DeviceId;
use owncord_voice::audio::{FRAME, MicProbe, Recording, RecordingState, probe_microphone};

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
