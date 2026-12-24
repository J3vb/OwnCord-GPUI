// Modified for OwnCord-GPUI: the cryptors of local and received tracks. See patches/README.md.
// Copyright 2025 LiveKit, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use std::{collections::HashMap, sync::Arc};

use libwebrtc::{
    native::{
        frame_cryptor::{
            self as fc, DataPacketCryptor, EncryptedPacket, EncryptionAlgorithm, EncryptionState,
            FrameCryptor,
        },
        packet_trailer,
    },
    rtp_receiver::RtpReceiver,
    rtp_sender::RtpSender,
};
use livekit_protocol::PacketTrailerFeature;
use parking_lot::Mutex;

use super::{key_provider::KeyProvider, EncryptionType};
use crate::{
    e2ee::E2eeOptions,
    id::{ParticipantIdentity, TrackSid},
    participant::{LocalParticipant, RemoteParticipant},
    prelude::{LocalTrack, LocalTrackPublication, RemoteTrack, RemoteTrackPublication},
    rtc_engine::lk_runtime::LkRuntime,
};
use std::fmt::Debug;

type StateChangedHandler = Box<dyn Fn(ParticipantIdentity, EncryptionState) + Send>;

fn has_packet_trailer_features(features: &[i32]) -> bool {
    features.iter().any(|f| {
        *f == PacketTrailerFeature::PtfUserTimestamp as i32
            || *f == PacketTrailerFeature::PtfFrameId as i32
            || *f == PacketTrailerFeature::PtfUserData as i32
    })
}

fn needs_video_receiver_packet_trailer_handler(features: &[i32]) -> bool {
    has_packet_trailer_features(features)
}

// OWNCORD-PATCH: not in upstream, which uses the identity (patches/README.md, D-501).
/// The name of every cryptor. libwebrtc keeps a set of keys per name for as long as the room
/// lives, derives each new key for all of them, and no frame passes meanwhile. This name is that
/// of the call's own key (`KeyProvider::with_shared_key`), so there is one set.
const CRYPTOR: &str = "shared";

struct ManagerInner {
    options: Option<E2eeOptions>, // If Some, it means the e2ee was initialized
    enabled: bool,                // Used to enable/disable e2ee
    dc_encryption_enabled: bool,
    frame_cryptors: HashMap<(ParticipantIdentity, TrackSid), FrameCryptor>,
    data_packet_cryptor: Option<DataPacketCryptor>,
    // OWNCORD-PATCH: not in upstream (patches/README.md, D-501), as all about `senders` below.
    /// What encrypts each local track now, by the track's own id: the server chooses neither
    /// that id nor whether there is a cryptor. The number is new for every publish.
    senders: HashMap<String, (u64, FrameCryptor)>,
    /// The key index local tracks are sent with.
    send_key_index: i32,
    publishes: u64,
}

// OWNCORD-PATCH: not in upstream (patches/README.md, D-501).
/// What decrypts a received track. It is on the receiver from before the first packet, and
/// goes with the track from there.
#[derive(Clone)]
pub struct ReceiverCryptor(FrameCryptor);

impl Debug for ReceiverCryptor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReceiverCryptor").finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub struct E2eeManager {
    inner: Arc<Mutex<ManagerInner>>,
    /// What received tracks are decrypted with; none without E2EE options.
    receive_key: Option<fc::KeyProvider>,
    state_changed: Arc<Mutex<Option<StateChangedHandler>>>,
}

impl E2eeManager {
    /// E2eeOptions is an optional parameter. We may support to reconfigure e2ee after connect in
    /// the future.
    pub(crate) fn new(options: Option<E2eeOptions>, with_dc_encryption: bool) -> Self {
        // Create DataPacketCryptor whenever E2EE options are available
        // This allows for decryption even if we're not encrypting our own data
        let data_packet_cryptor = options.as_ref().map(|opts| {
            DataPacketCryptor::new(EncryptionAlgorithm::AesGcm, opts.key_provider.handle.clone())
        });

        Self {
            receive_key: options.as_ref().map(|options| options.key_provider.handle.clone()),
            inner: Arc::new(Mutex::new(ManagerInner {
                enabled: options.is_some(), // Enabled by default if options is provided
                dc_encryption_enabled: options.is_some() && with_dc_encryption,
                options,
                frame_cryptors: HashMap::new(),
                data_packet_cryptor,
                senders: HashMap::new(),
                send_key_index: 0,
                publishes: 0,
            })),
            state_changed: Default::default(),
        }
    }

    pub(crate) fn cleanup(&self) {
        let mut inner = self.inner.lock();
        for cryptor in inner.frame_cryptors.values() {
            cryptor.set_enabled(false);
        }
        inner.frame_cryptors.clear();
        inner.senders.clear();
    }

    /// Register to e2ee state changes
    /// Used by the room to dispatch the event to the room dispatcher
    pub(crate) fn on_state_changed(
        &self,
        handler: impl Fn(ParticipantIdentity, EncryptionState) + Send + 'static,
    ) {
        *self.state_changed.lock() = Some(Box::new(handler));
    }

    pub(crate) fn initialized(&self) -> bool {
        self.inner.lock().options.is_some()
    }

    // OWNCORD-PATCH: not in upstream (patches/README.md, D-501).
    /// Called on the signalling thread as soon as a track arrives. The answer that lets its
    /// packets in comes after that, so none is taken without the cryptor.
    ///
    /// It takes no lock: another thread may hold one of ours while it waits for this thread.
    pub(crate) fn on_receiver(&self, receiver: RtpReceiver) -> Option<ReceiverCryptor> {
        let cryptor = FrameCryptor::new_for_rtp_receiver(
            LkRuntime::instance().pc_factory(),
            CRYPTOR.to_owned(),
            EncryptionAlgorithm::AesGcm,
            self.receive_key.clone()?,
            receiver,
        );
        cryptor.set_enabled(true);
        Some(ReceiverCryptor(cryptor))
    }

    pub(crate) fn on_track_subscribed(
        &self,
        track: RemoteTrack,
        publication: RemoteTrackPublication,
        identity: ParticipantIdentity,
    ) {
        // OWNCORD-PATCH: not in upstream (patches/README.md, D-501).
        // The receiver has one place for what goes over its frames, and with E2EE options that
        // is the cryptor's: no trailers are read then.
        if self.initialized() {
            let encrypted = publication.encryption_type() != EncryptionType::None;
            let Some(ReceiverCryptor(cryptor)) = track.cryptor().filter(|_| encrypted) else {
                // Not listed, so that nobody takes it for encrypted. The cryptor stays on the
                // receiver, and nothing plain passes it.
                return self.remove_frame_cryptor(identity, publication.sid());
            };
            self.setup_cryptor(&cryptor, identity.clone());
            let mut inner = self.inner.lock();
            cryptor.set_enabled(inner.enabled);
            inner.frame_cryptors.insert((identity, publication.sid()), cryptor);
            return;
        }

        let receiver = track.transceiver().unwrap().receiver();
        let needs_packet_trailer_handler = needs_video_receiver_packet_trailer_handler(
            &publication.proto_info().packet_trailer_features,
        );

        if let RemoteTrack::Video(video_track) = &track {
            if needs_packet_trailer_handler {
                let handler = packet_trailer::create_receiver_handler(
                    LkRuntime::instance().pc_factory(),
                    &receiver,
                );
                video_track.set_packet_trailer_handler(handler);
                log::info!(
                    "attached packet_trailer handler for subscribed track {} from {}",
                    publication.sid(),
                    identity,
                );
            } else {
                log::debug!(
                    "skipping packet_trailer handler for subscribed track {} from {} without advertised packet trailer support",
                    publication.sid(),
                    identity,
                );
            }
        }
    }

    pub(crate) fn on_local_track_published(
        &self,
        track: LocalTrack,
        publication: LocalTrackPublication,
        identity: ParticipantIdentity,
    ) {
        let sender = track.transceiver().unwrap().sender();

        let packet_trailer_handler = if let LocalTrack::Video(video_track) = &track {
            let handler = video_track.packet_trailer_handler();
            if handler.is_some() {
                log::info!(
                    "packet_trailer enabled for published track {} from {}",
                    publication.sid(),
                    identity,
                );
            } else {
                log::info!(
                    "packet_trailer not enabled for published track {} from {}",
                    publication.sid(),
                    identity,
                );
            }
            handler
        } else {
            None
        };

        // Encrypted whatever the server says about the publication.
        if !self.initialized() {
            return;
        }

        let frame_cryptor = self.setup_rtp_sender(sender);
        if let Some(handler) = packet_trailer_handler.as_ref() {
            frame_cryptor.set_packet_trailer_handler(handler);
        }
        self.setup_cryptor(&frame_cryptor, identity.clone());

        let mut inner = self.inner.lock();
        frame_cryptor.set_key_index(inner.send_key_index);
        inner.publishes += 1;
        let sender = (inner.publishes, frame_cryptor.clone());
        inner.senders.insert(track.rtc_track().id(), sender);
        inner.frame_cryptors.insert((identity, publication.sid()), frame_cryptor.clone());
    }

    fn setup_cryptor(&self, frame_cryptor: &FrameCryptor, identity: ParticipantIdentity) {
        let state_changed = self.state_changed.clone();
        frame_cryptor.on_state_change(Some(Box::new(move |_, state| {
            if let Some(state_changed) = state_changed.lock().as_ref() {
                state_changed(identity.clone(), state);
            }
        })));
    }

    /// Called by the room
    pub(crate) fn on_local_track_unpublished(
        &self,
        publication: LocalTrackPublication,
        participant: LocalParticipant,
    ) {
        if let Some(track) = publication.track() {
            self.inner.lock().senders.remove(&track.rtc_track().id());
        }
        self.remove_frame_cryptor(participant.identity(), publication.sid());
    }

    /// Sends every local track with the key at `index` from now on, also those published later.
    pub fn set_send_key_index(&self, index: i32) {
        let mut inner = self.inner.lock();
        inner.send_key_index = index;
        for (_, cryptor) in inner.senders.values() {
            cryptor.set_key_index(index);
        }
    }

    /// Which publish the local track with this id (`rtc_track().id()`) is sent encrypted by now;
    /// `None` while it has no cryptor.
    pub fn sent_encrypted(&self, track: &str) -> Option<u64> {
        self.inner.lock().senders.get(track).map(|(publish, _)| *publish)
    }

    /// Called by the room
    pub(crate) fn on_track_unsubscribed(
        &self,
        _: RemoteTrack,
        publication: RemoteTrackPublication,
        participant: RemoteParticipant,
    ) {
        self.remove_frame_cryptor(participant.identity(), publication.sid());
    }

    pub fn frame_cryptors(&self) -> HashMap<(ParticipantIdentity, TrackSid), FrameCryptor> {
        self.inner.lock().frame_cryptors.clone()
    }

    pub fn enabled(&self) -> bool {
        self.inner.lock().enabled && self.initialized()
    }

    pub fn is_dc_encryption_enabled(&self) -> bool {
        self.inner.lock().dc_encryption_enabled
    }

    pub fn set_enabled(&self, enabled: bool) {
        let mut inner = self.inner.lock();
        if inner.enabled == enabled {
            return;
        }

        inner.enabled = enabled;
        for (_, cryptor) in inner.frame_cryptors.iter() {
            cryptor.set_enabled(enabled);
        }
    }

    pub fn key_provider(&self) -> Option<KeyProvider> {
        let inner = self.inner.lock();
        inner.options.as_ref().map(|opts| opts.key_provider.clone())
    }

    pub fn encryption_type(&self) -> EncryptionType {
        let inner = self.inner.lock();
        inner.options.as_ref().map(|opts| opts.encryption_type).unwrap_or(EncryptionType::None)
    }

    fn setup_rtp_sender(&self, sender: RtpSender) -> FrameCryptor {
        let inner = self.inner.lock();
        let options = inner.options.as_ref().unwrap();

        let frame_cryptor = FrameCryptor::new_for_rtp_sender(
            LkRuntime::instance().pc_factory(),
            CRYPTOR.to_owned(),
            EncryptionAlgorithm::AesGcm,
            options.key_provider.handle.clone(),
            sender,
        );
        frame_cryptor.set_enabled(inner.enabled);
        frame_cryptor
    }

    pub(crate) fn remove_frame_cryptor(
        &self,
        participant_identity: ParticipantIdentity,
        track_sid: TrackSid,
    ) {
        log::debug!("removing frame cryptor for {}", participant_identity);

        let mut inner = self.inner.lock();
        inner.frame_cryptors.remove(&(participant_identity, track_sid));
    }

    /// Decrypt data received from a data channel
    pub(crate) fn decrypt_data(
        &self,
        data: Vec<u8>,
        iv: Vec<u8>,
        key_index: u32,
        participant_identity: &str,
    ) -> Option<Vec<u8>> {
        let inner = self.inner.lock();

        let data_packet_cryptor = inner.data_packet_cryptor.as_ref()?;

        let encrypted_packet = EncryptedPacket { data, iv, key_index };
        match data_packet_cryptor.decrypt(participant_identity, &encrypted_packet) {
            Ok(decrypted_data) => Some(decrypted_data),
            Err(e) => {
                log::warn!("handle_encrypted_data error: {}", e);
                None
            }
        }
    }

    /// Encrypt data for transmission over a data channel
    pub(crate) fn encrypt_data(
        &self,
        data: Vec<u8>,
        participant_identity: &ParticipantIdentity,
        key_index: u32,
    ) -> Result<EncryptedPacket, Box<dyn std::error::Error>> {
        let inner = self.inner.lock();

        let data_packet_cryptor =
            inner.data_packet_cryptor.as_ref().ok_or("DataPacketCryptor is not initialized")?;

        data_packet_cryptor.encrypt(participant_identity.as_str(), key_index, &data)
    }
}

impl Debug for E2eeManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("E2eeManager")
            .field("enabled", &self.inner.lock().enabled)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use libwebrtc::{audio_source::native::NativeAudioSource, prelude::*};
    use livekit_protocol as proto;

    use super::*;
    use crate::{
        e2ee::key_provider::KeyProviderOptions,
        track::{LocalAudioTrack, RemoteVideoTrack},
    };

    fn manager() -> E2eeManager {
        let key_provider = KeyProvider::with_shared_key(KeyProviderOptions::default(), vec![1; 32]);
        let options = E2eeOptions { encryption_type: EncryptionType::Gcm, key_provider };
        E2eeManager::new(Some(options), false)
    }

    fn names(manager: &E2eeManager) -> Vec<String> {
        manager.inner.lock().senders.values().map(|(_, c)| c.participant_id()).collect()
    }

    fn sid(sid: &str) -> TrackSid {
        sid.to_owned().try_into().unwrap()
    }

    /// The server answers without encryption, and with one id for two tracks.
    #[test]
    fn a_local_track_is_sent_encrypted_whatever_the_server_answers() {
        let manager = manager();
        // Outlives the tracks made below.
        let runtime = LkRuntime::instance();
        let pc = runtime.pc_factory().create_peer_connection(RtcConfiguration::default()).unwrap();
        let publish = |track: &LocalAudioTrack| {
            let init = RtpTransceiverInit {
                direction: RtpTransceiverDirection::SendOnly,
                stream_ids: Vec::new(),
                send_encodings: Vec::new(),
            };
            let transceiver = pc.add_transceiver(track.rtc_track().into(), init).unwrap();
            track.set_transceiver(Some(transceiver));
            let info = proto::TrackInfo {
                sid: "TR_same".into(),
                encryption: proto::encryption::Type::None as i32,
                ..Default::default()
            };
            let track = LocalTrack::Audio(track.clone());
            let publication = LocalTrackPublication::new(info, track.clone());
            manager.on_local_track_published(track, publication, "user-1".to_owned().into());
        };
        let track = || {
            let source = NativeAudioSource::new(AudioSourceOptions::default(), 48_000, 1, 0);
            LocalAudioTrack::create_audio_track("", RtcAudioSource::Native(source))
        };
        let indices = || -> Vec<i32> {
            manager.inner.lock().senders.values().map(|(_, c)| c.key_index()).collect()
        };
        let (first, second) = (track(), track());
        manager.set_send_key_index(1);
        publish(&first);
        publish(&second);
        let sent = |track: &LocalAudioTrack| manager.sent_encrypted(&track.rtc_track().id());
        assert_eq!([sent(&first), sent(&second)], [Some(1), Some(2)]);
        assert_eq!(indices(), [1, 1]);
        assert_eq!(names(&manager), [CRYPTOR, CRYPTOR]);
        manager.set_send_key_index(0);
        assert_eq!(indices(), [0, 0]);
        // Published again after a reconnect: another cryptor, another number.
        publish(&first);
        assert_eq!([sent(&first), sent(&second)], [Some(3), Some(2)]);
    }

    /// Encrypted when it was published and plain when the track is here, with trailers.
    #[test]
    fn a_received_track_has_its_cryptor_or_is_not_listed() {
        use proto::encryption::Type;

        let manager = manager();
        let runtime = LkRuntime::instance();
        let pc = runtime.pc_factory().create_peer_connection(RtcConfiguration::default()).unwrap();
        let info = |encryption: Type| proto::TrackInfo {
            sid: "TR_1".into(),
            r#type: proto::TrackType::Video as i32,
            encryption: encryption as i32,
            packet_trailer_features: vec![PacketTrailerFeature::PtfFrameId as i32],
            ..Default::default()
        };
        let identity = ParticipantIdentity::from("user-1".to_owned());
        for (published, now, listed) in [
            (Type::Gcm, Type::Gcm, true),
            (Type::None, Type::None, false),
            (Type::Gcm, Type::None, true),
            (Type::None, Type::Gcm, false),
        ] {
            let init = RtpTransceiverInit {
                direction: RtpTransceiverDirection::RecvOnly,
                stream_ids: Vec::new(),
                send_encodings: Vec::new(),
            };
            let transceiver = pc.add_transceiver_for_media(MediaType::Video, init).unwrap();
            let receiver = transceiver.receiver();
            let Some(MediaStreamTrack::Video(rtc)) = receiver.track() else { panic!("no video") };
            let video = RemoteVideoTrack::new(sid("TR_1"), String::new(), rtc);
            video.set_transceiver(Some(transceiver));
            let cryptor = manager.on_receiver(receiver).unwrap();
            assert_eq!(cryptor.0.participant_id(), CRYPTOR);
            video.set_cryptor(Some(cryptor));
            let publication = RemoteTrackPublication::new(info(published), None, true);
            publication.update_info(info(now));
            let track = RemoteTrack::Video(video.clone());
            manager.on_track_subscribed(track, publication.clone(), identity.clone());
            let encrypted = publication.encryption_type() != EncryptionType::None;
            assert_eq!(encrypted, listed, "{published:?} {now:?}");
            let has = manager.frame_cryptors().contains_key(&(identity.clone(), sid("TR_1")));
            assert_eq!(has, listed, "{published:?} {now:?}");
            assert!(video.packet_trailer_handler().is_none());
        }
    }

    #[test]
    fn receiver_packet_trailer_handler_is_skipped_without_features() {
        assert!(!needs_video_receiver_packet_trailer_handler(&[]));
    }

    #[test]
    fn receiver_packet_trailer_handler_is_needed_for_user_timestamp() {
        let features = [PacketTrailerFeature::PtfUserTimestamp as i32];

        assert!(needs_video_receiver_packet_trailer_handler(&features));
    }

    #[test]
    fn receiver_packet_trailer_handler_is_needed_for_frame_id() {
        let features = [PacketTrailerFeature::PtfFrameId as i32];

        assert!(needs_video_receiver_packet_trailer_handler(&features));
    }

    #[test]
    fn receiver_packet_trailer_handler_is_needed_for_user_data() {
        let features = [PacketTrailerFeature::PtfUserData as i32];

        assert!(needs_video_receiver_packet_trailer_handler(&features));
    }
}
