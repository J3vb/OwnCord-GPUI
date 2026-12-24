//! The audio that is not part of a call: the app's own sounds, the playback
//! of a voice message, the recording of one and the microphone test.

mod chimes;
mod clip;
mod mic_check;
mod recording;

pub use chimes::{MAX_SOUNDS, SoundOutput, SoundSamples};
pub use clip::{ClipFill, ClipOutput};
pub use mic_check::{MicProbe, probe_microphone};
pub use recording::{RecordedFrames, Recording, RecordingState};
