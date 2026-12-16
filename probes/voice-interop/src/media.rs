//! LiveKit side: connect with GCM frame E2EE, publish a sine tone, meter
//! every remote audio track. livekit =0.13.0, unpatched.
//! Room options mirror the current client's native session
//! (J3vb/OwnCord Client/src-tauri/src/native_voice/session.rs, AGPL-3.0).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use livekit::e2ee::key_provider::{KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::prelude::*;
use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_source::AudioSourceOptions;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::emit;

pub const SAMPLE_RATE: u32 = 48_000;
pub const TONE_AMPLITUDE: f64 = 8000.0;

/// Per remote identity: the RMS (of i16 full scale) of each decoded second.
pub type Levels = Arc<Mutex<BTreeMap<String, Vec<f64>>>>;

pub struct Media {
    pub room: Room,
    pub key_provider: KeyProvider,
    pub events: Option<UnboundedReceiver<RoomEvent>>,
    tone: Option<tokio::task::JoinHandle<()>>,
}

/// livekit-client's ExternalE2EEKeyProvider: no ratchet, no failure
/// tolerance, default salt, PBKDF2.
fn key_provider_options() -> KeyProviderOptions {
    KeyProviderOptions {
        ratchet_window_size: 0,
        failure_tolerance: -1,
        ..Default::default()
    }
}

pub fn check_slot(slot: u8) -> i32 {
    // The SDK aborts on an index outside its key ring (G-021); slots are 0/1.
    assert!(slot <= 1, "key slot out of range");
    slot as i32
}

impl Media {
    pub async fn connect(
        url: &str,
        token: &str,
        material: Vec<u8>,
        slot: u8,
    ) -> anyhow::Result<Self> {
        let key_provider = KeyProvider::with_shared_key(key_provider_options(), material.clone());
        if slot != 0 {
            key_provider.set_shared_key(material, check_slot(slot));
        }
        let mut options = RoomOptions::default();
        options.single_peer_connection = false;
        // `e2ee` (not `encryption`): `encryption` also turns on data-channel
        // encryption, which livekit-client's e2ee path does not speak.
        #[allow(deprecated)]
        {
            options.e2ee = Some(E2eeOptions {
                encryption_type: EncryptionType::Gcm,
                key_provider: key_provider.clone(),
            });
        }
        let (room, events) = Room::connect(url, token, options).await?;
        room.e2ee_manager().set_enabled(true);
        Ok(Self {
            room,
            key_provider,
            events: Some(events),
            tone: None,
        })
    }

    pub async fn publish_tone(&mut self, hz: f64, slot: u8) -> anyhow::Result<()> {
        let source = NativeAudioSource::new(AudioSourceOptions::default(), SAMPLE_RATE, 1, 100);
        let track = LocalAudioTrack::create_audio_track(
            "probe-tone",
            livekit::webrtc::audio_source::RtcAudioSource::Native(source.clone()),
        );
        let publication = self
            .room
            .local_participant()
            .publish_track(
                LocalTrack::Audio(track),
                TrackPublishOptions {
                    source: TrackSource::Microphone,
                    ..Default::default()
                },
            )
            .await?;
        anyhow::ensure!(
            publication.encryption_type() != EncryptionType::None,
            "the media server did not accept the track as encrypted"
        );
        self.use_slot(slot);
        self.tone = Some(tokio::spawn(play_tone(source, hz)));
        emit(
            serde_json::json!({"event": "published", "sid": publication.sid().to_string(), "encryption": format!("{:?}", publication.encryption_type())}),
        );
        Ok(())
    }

    /// Put a key in `slot` (receive) without changing the send slot.
    pub fn stage_key(&self, material: Vec<u8>, slot: u8) {
        self.key_provider.set_shared_key(material, check_slot(slot));
    }

    /// Put a key in `slot` and send with it now.
    pub fn use_key(&self, material: Vec<u8>, slot: u8) {
        self.stage_key(material, slot);
        self.use_slot(slot);
    }

    /// 0.13 has no `set_sender_key_index`: set the index on our own
    /// sender frame cryptors.
    pub fn use_slot(&self, slot: u8) {
        let me = self.room.local_participant().identity();
        for ((identity, _), cryptor) in self.room.e2ee_manager().frame_cryptors() {
            if identity == me {
                cryptor.set_key_index(check_slot(slot));
            }
        }
    }

    pub async fn close(mut self) {
        if let Some(t) = self.tone.take() {
            t.abort();
        }
        let _ = self.room.close().await;
    }
}

async fn play_tone(source: NativeAudioSource, hz: f64) {
    let samples = (SAMPLE_RATE / 100) as usize;
    let step = 2.0 * std::f64::consts::PI * hz / SAMPLE_RATE as f64;
    let mut phase = 0.0f64;
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    loop {
        tick.tick().await;
        let data: Vec<i16> = (0..samples)
            .map(|_| {
                phase += step;
                (phase.sin() * TONE_AMPLITUDE) as i16
            })
            .collect();
        let frame = AudioFrame {
            data: data.into(),
            sample_rate: SAMPLE_RATE,
            num_channels: 1,
            samples_per_channel: samples as u32,
        };
        if source.capture_frame(&frame).await.is_err() {
            return;
        }
    }
}

/// Decode one remote audio track; record and print its RMS every second.
pub async fn meter(identity: String, track: RemoteAudioTrack, levels: Levels) {
    let mut stream = NativeAudioStream::new(track.rtc_track(), SAMPLE_RATE as i32, 1);
    let (mut sum, mut n) = (0.0f64, 0u64);
    let mut last = tokio::time::Instant::now();
    while let Some(frame) = stream.next().await {
        for &s in frame.data.iter() {
            sum += (s as f64) * (s as f64);
        }
        n += frame.data.len() as u64;
        if last.elapsed() >= Duration::from_secs(1) {
            let rms = if n == 0 { 0.0 } else { (sum / n as f64).sqrt() };
            levels
                .lock()
                .unwrap()
                .entry(identity.clone())
                .or_default()
                .push(rms);
            emit(serde_json::json!({"event": "audio", "identity": identity, "rms": rms.round()}));
            sum = 0.0;
            n = 0;
            last = tokio::time::Instant::now();
        }
    }
}
