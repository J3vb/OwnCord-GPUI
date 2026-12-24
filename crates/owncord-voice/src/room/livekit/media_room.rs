//! The joined LiveKit room as the engine's [`MediaRoom`].

use std::sync::{Arc, Mutex, PoisonError};

use livekit::e2ee::key_provider::KeyProvider;
use livekit::options::TrackPublishOptions;
use livekit::prelude::{LocalAudioTrack, LocalTrack, Room, TrackSource};
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_source::{AudioSourceOptions, RtcAudioSource};
use owncord_crypto::KeySlot;
use owncord_voice_api::{SharedSound, VideoSource};
use tokio::task::JoinHandle;

use super::super::{
    BoxFuture, LocalMic, LocalSound, LocalVideo, MediaRoom, PublishFailed, RoomCounters,
    StreamCounters, VideoSpec, WantedSounds, WantedVideo, receive_sound, stats, stereo,
    video_track::LiveKitVideo,
};
use super::{
    CLOSE_TIMEOUT, COUNTERS_TIMEOUT, Checked, LiveKitMic, LiveKitSound, Receivers, SendSlot,
    SourceSink, mic_encoding, publish, set_key, sound_options, use_slot,
};
use crate::audio::SAMPLE_RATE;

pub(super) struct LiveKitRoom {
    pub(super) room: Arc<Room>,
    pub(super) provider: KeyProvider,
    pub(super) send: Arc<SendSlot>,
    pub(super) checked: Checked,
    pub(super) receivers: Arc<Receivers>,
    pub(super) forward: Mutex<Option<JoinHandle<()>>>,
}

impl LiveKitRoom {
    fn take_forward(&self) -> Option<JoinHandle<()>> {
        self.forward
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

impl MediaRoom for LiveKitRoom {
    fn set_key(&self, slot: KeySlot, material: &[u8]) -> bool {
        set_key(&self.provider, slot, material)
    }

    fn send_with(&self, slot: KeySlot) {
        self.send.apply(Some(slot), |slot| {
            use_slot(&self.room, &self.provider, slot)
        });
    }

    fn publish_microphone(
        &self,
        bitrate: Option<u32>,
    ) -> BoxFuture<Result<Box<dyn LocalMic>, PublishFailed>> {
        let (room, provider, send) = (self.room.clone(), self.provider.clone(), self.send.clone());
        let checked = self.checked.clone();
        Box::pin(async move {
            // Unbuffered (queue 0): the sender hands over whole 10 ms frames
            // and `capture_frame` completes at once.
            let source = NativeAudioSource::new(AudioSourceOptions::default(), SAMPLE_RATE, 1, 0);
            let track = LocalAudioTrack::create_audio_track(
                "microphone",
                RtcAudioSource::Native(source.clone()),
            );
            let options = TrackPublishOptions {
                source: TrackSource::Microphone,
                // Without one: the SDK's own (48 kbit/s).
                audio_encoding: bitrate.map(mic_encoding),
                ..TrackPublishOptions::default()
            };
            let audio = LocalTrack::Audio(track.clone());
            publish(&room, &provider, &send, &checked, audio, options).await?;
            Ok(Box::new(LiveKitMic {
                room,
                track: track.clone(),
                sink: Arc::new(SourceSink {
                    track,
                    source,
                    checked,
                }),
            }) as Box<dyn LocalMic>)
        })
    }

    fn publish_video(
        &self,
        spec: VideoSpec,
    ) -> BoxFuture<Result<Box<dyn LocalVideo>, PublishFailed>> {
        let (room, provider, send) = (self.room.clone(), self.provider.clone(), self.send.clone());
        let checked = self.checked.clone();
        Box::pin(async move {
            let (track, source) = spec.track();
            let video = LocalTrack::Video(track.clone());
            publish(&room, &provider, &send, &checked, video, spec.options()).await?;
            let video = LiveKitVideo::new(room, track, source, checked);
            Ok(Box::new(video) as Box<dyn LocalVideo>)
        })
    }

    fn publish_sound(
        &self,
        sound: SharedSound,
    ) -> BoxFuture<Result<Box<dyn LocalSound>, PublishFailed>> {
        let (room, provider, send) = (self.room.clone(), self.provider.clone(), self.send.clone());
        let checked = self.checked.clone();
        Box::pin(async move {
            // Unbuffered, as the microphone: the capture paces it.
            let source = NativeAudioSource::new(AudioSourceOptions::default(), SAMPLE_RATE, 2, 0);
            let track = LocalAudioTrack::create_audio_track(
                receive_sound::track_name(sound),
                RtcAudioSource::Native(source.clone()),
            );
            let audio = LocalTrack::Audio(track.clone());
            publish(&room, &provider, &send, &checked, audio, sound_options()).await?;
            stereo::watch(room.local_participant(), track.sid());
            Ok(Box::new(LiveKitSound {
                room,
                sink: Arc::new(SourceSink {
                    track,
                    source,
                    checked,
                }),
            }) as Box<dyn LocalSound>)
        })
    }

    fn receive_video(&self, wanted: WantedVideo) -> Vec<VideoSource> {
        self.receivers.video.want(wanted)
    }

    fn receive_sounds(&self, wanted: WantedSounds) {
        self.receivers.sounds.want(wanted);
    }

    fn counters(&self) -> BoxFuture<Option<RoomCounters>> {
        let room = self.room.clone();
        Box::pin(async move {
            let reports = tokio::time::timeout(COUNTERS_TIMEOUT, room.get_stats())
                .await
                .ok()?
                .ok()?;
            let mut all = reports.publisher_stats;
            all.extend(reports.subscriber_stats);
            Some(stats::read(&all))
        })
    }

    fn video_counters(&self, source: VideoSource) -> BoxFuture<Option<StreamCounters>> {
        self.receivers.video.counters(source)
    }

    fn close(&self) -> BoxFuture<()> {
        let forward = self.take_forward();
        let room = self.room.clone();
        Box::pin(async move {
            if let Some(forward) = forward {
                forward.abort();
                let _ = forward.await;
            }
            let _ = tokio::time::timeout(CLOSE_TIMEOUT, room.close()).await;
        })
    }
}

impl Drop for LiveKitRoom {
    fn drop(&mut self) {
        if let Some(forward) = self.take_forward() {
            forward.abort();
        }
    }
}
