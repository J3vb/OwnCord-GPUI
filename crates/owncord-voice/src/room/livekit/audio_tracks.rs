//! This client's published audio: the microphone and the shared sounds, and
//! what feeds their sources.

use std::sync::Arc;

use futures_util::FutureExt;
use livekit::options::audio::MUSIC_HIGH_QUALITY_STEREO;
use livekit::options::{AudioEncoding, TrackPublishOptions};
use livekit::prelude::{LocalAudioTrack, Room, TrackSource};
use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::native::NativeAudioSource;

use super::super::{BoxFuture, LocalMic, LocalSound};
use super::{Checked, withdraw};
use crate::app_sound::{Block, SoundSink};
use crate::audio::{FRAME, FrameSink, SAMPLE_RATE};

/// The bit rate a microphone is sent with, inside what Opus takes.
pub(super) fn mic_encoding(bitrate: u32) -> AudioEncoding {
    AudioEncoding {
        max_bitrate: u64::from(bitrate.clamp(6_000, 510_000)),
    }
}

/// The published microphone: its track and its source.
pub(super) struct LiveKitMic {
    pub(super) room: Arc<Room>,
    pub(super) track: LocalAudioTrack,
    pub(super) sink: Arc<SourceSink>,
}

impl LocalMic for LiveKitMic {
    fn sink(&self) -> Arc<dyn FrameSink> {
        self.sink.clone()
    }

    fn set_muted(&self, muted: bool) {
        if muted {
            self.track.mute();
        } else {
            self.track.unmute();
        }
    }

    fn is_published(&self) -> bool {
        self.room
            .local_participant()
            .track_publications()
            .contains_key(&self.track.sid())
    }

    fn withdraw(self: Box<Self>) -> BoxFuture<()> {
        Box::pin(async move {
            withdraw(&self.room, &self.sink.checked, self.track.sid()).await;
        })
    }
}

/// How music and a screen's sound are sent, as the current client does.
pub(super) fn sound_options() -> TrackPublishOptions {
    TrackPublishOptions {
        source: TrackSource::ScreenshareAudio,
        dtx: false,
        red: false,
        audio_encoding: Some(MUSIC_HIGH_QUALITY_STEREO.encoding),
        stereo: true,
        ..TrackPublishOptions::default()
    }
}

/// A published shared sound.
pub(super) struct LiveKitSound {
    pub(super) room: Arc<Room>,
    pub(super) sink: Arc<SourceSink>,
}

impl LocalSound for LiveKitSound {
    fn sink(&self) -> Arc<dyn SoundSink> {
        self.sink.clone()
    }

    fn is_published(&self) -> bool {
        self.room
            .local_participant()
            .track_publications()
            .contains_key(&self.sink.track.sid())
    }

    fn withdraw(self: Box<Self>) -> BoxFuture<()> {
        Box::pin(async move {
            let SourceSink { track, checked, .. } = &*self.sink;
            withdraw(&self.room, checked, track.sid()).await;
        })
    }
}

/// Feeds an audio track's source while its publication is a checked one.
pub(super) struct SourceSink {
    pub(super) track: LocalAudioTrack,
    pub(super) source: NativeAudioSource,
    pub(super) checked: Checked,
}

impl FrameSink for SourceSink {
    fn capture(&self, frame: &[i16; FRAME]) {
        self.feed(frame, 1);
    }
}

impl SoundSink for SourceSink {
    fn sound(&self, block: &Block) {
        self.feed(block, 2);
    }
}

impl SourceSink {
    /// Sends 10 ms with `channels` samples a frame.
    fn feed(&self, samples: &[i16], channels: u32) {
        if !self.checked.contains(&self.track.sid()) {
            return;
        }
        let frame = AudioFrame {
            data: samples.into(),
            sample_rate: SAMPLE_RATE,
            num_channels: channels,
            samples_per_channel: SAMPLES_PER_FRAME,
        };
        // Unbuffered source: the future is ready on its first poll.
        if let Some(Err(e)) = self.source.capture_frame(&frame).now_or_never() {
            tracing::debug!(target: "owncord_voice", error = %e.message, "frame not captured");
        }
    }
}

#[expect(clippy::cast_possible_truncation, reason = "480 fits u32")]
pub(super) const SAMPLES_PER_FRAME: u32 = FRAME as u32;

#[cfg(test)]
mod policy_tests {
    use super::*;

    #[test]
    fn the_microphone_s_bit_rate_stays_in_what_opus_takes() {
        for (asked, sent) in [(0, 6_000), (64_000, 64_000), (900_000, 510_000)] {
            assert_eq!(mic_encoding(asked).max_bitrate, sent);
        }
    }
}
