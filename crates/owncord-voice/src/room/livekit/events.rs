//! The room's events handed to the engine: connection changes, remote
//! tracks, speaking flags and frame cryptor states.

use std::sync::Arc;

use futures_util::StreamExt;
use livekit::e2ee::EncryptionType;
use livekit::e2ee::key_provider::KeyProvider;
use livekit::prelude::{
    Participant, RemoteTrack, RemoteTrackPublication, Room, RoomEvent, TrackKind, TrackPublication,
    TrackSource,
};
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::webrtc::native::frame_cryptor::EncryptionState;
use owncord_proto::UserId;
use tokio::sync::mpsc;

use super::super::{
    RemoteAudio, RoomSignal, VideoSignal, identity_user, receive_sound, receive_video, stereo,
};
use super::checked::ask_again;
use super::{
    Checked, Receivers, SAMPLE_RATE_I32, SendSlot, Subscription, classify_subscription, rights,
    subscribe, unpublish, use_slot,
};
use crate::audio::Sound;

/// Hands the room's connection events and remote tracks to the engine, asks for the tracks this client plays, and keeps the send slot
/// on tracks published later.
pub(super) async fn forward(
    mut events: tokio::sync::mpsc::UnboundedReceiver<RoomEvent>,
    tx: mpsc::Sender<RoomSignal>,
    room: Arc<Room>,
    provider: KeyProvider,
    send: Arc<SendSlot>,
    checked: Checked,
    receivers: Arc<Receivers>,
) {
    let Receivers { video, sounds } = &*receivers;
    let mut flags = SpeakingFlags::default();
    while let Some(event) = events.recv().await {
        let signal = match event {
            RoomEvent::Reconnecting => RoomSignal::Reconnecting,
            RoomEvent::Reconnected => {
                ask_again(&room);
                flags.reconnected(speaking(&room));
                RoomSignal::Reconnected
            }
            RoomEvent::Disconnected { reason } => {
                tracing::info!(target: "owncord_voice", ?reason, "media connection ended");
                RoomSignal::Lost
            }
            // Those here before this client; the first event of the room.
            RoomEvent::Connected {
                participants_with_tracks,
            } => {
                for (participant, publications) in participants_with_tracks {
                    for signal in publications
                        .iter()
                        .filter_map(|p| subscribe(&participant, p, &receivers))
                    {
                        if tx.send(signal).await.is_err() {
                            return;
                        }
                    }
                }
                continue;
            }
            RoomEvent::TrackPublished {
                publication,
                participant,
            } => match subscribe(&participant, &publication, &receivers) {
                Some(signal) => signal,
                None => continue,
            },
            RoomEvent::TrackUnpublished {
                publication,
                participant,
            } => {
                if let Some(source) = receive_sound::source(&participant, &publication) {
                    match sounds.gone(source, &publication) {
                        Some(left) => RoomSignal::SharedSounds(left),
                        None => continue,
                    }
                } else {
                    let source = receive_video::source(&participant, &publication);
                    match source.and_then(|s| video.gone(s, &publication)) {
                        Some(gone) => RoomSignal::Video(gone),
                        None => continue,
                    }
                }
            }
            RoomEvent::TrackMuted {
                publication: TrackPublication::Remote(p),
                ..
            } if p.kind() == TrackKind::Video => muted(&p, true),
            RoomEvent::TrackUnmuted {
                publication: TrackPublication::Remote(p),
                ..
            } if p.kind() == TrackKind::Video => muted(&p, false),
            RoomEvent::LocalTrackUnpublished { publication, .. } => {
                checked.remove(&publication.sid());
                continue;
            }
            RoomEvent::LocalTrackPublished { publication, .. } => {
                send.apply(None, |slot| use_slot(&room, &provider, slot));
                if publication.encryption_type() != EncryptionType::None {
                    checked.add(publication.sid());
                    continue;
                }
                // Never send media the server took unencrypted.
                unpublish(&room, &publication.sid()).await;
                RoomSignal::Withdrawn
            }
            // After a full reconnect, under a new id.
            RoomEvent::LocalTrackRepublished {
                previous_sid,
                publication,
                participant,
                ..
            } => {
                let sid = publication.sid();
                if checked.ended_meanwhile(&previous_sid, &sid) {
                    unpublish(&room, &sid).await;
                } else if publication.source() == TrackSource::ScreenshareAudio {
                    stereo::watch(participant, sid);
                }
                continue;
            }
            RoomEvent::ParticipantPermissionChanged {
                participant: Participant::Local(_),
                permission: Some(p),
            } => RoomSignal::Rights(rights(p.can_publish, &p.can_publish_sources)),
            RoomEvent::TrackSubscribed {
                track: RemoteTrack::Audio(track),
                publication,
                participant,
            } => {
                let shared = receive_sound::source(&participant, &publication);
                let sound = match shared {
                    Some(source) => Sound::Shared(source.sound),
                    None if publication.source() == TrackSource::Microphone => Sound::Voice,
                    // Nothing here plays it.
                    None => {
                        publication.set_subscribed(false);
                        continue;
                    }
                };
                let cryptor = room
                    .e2ee_manager()
                    .frame_cryptors()
                    .contains_key(&(participant.identity(), publication.sid()));
                if classify_subscription(publication.encryption_type(), cryptor)
                    == Subscription::Refuse
                {
                    // Never play media the publisher did not encrypt.
                    publication.set_subscribed(false);
                    RoomSignal::RemoteAudioRefused {
                        user: identity_user(participant.identity().as_str()),
                    }
                } else {
                    if shared.is_some_and(|source| !sounds.arrived(source, &publication)) {
                        continue;
                    }
                    let channels = if sound.channels() == 2 { 2 } else { 1 };
                    let stream =
                        NativeAudioStream::new(track.rtc_track(), SAMPLE_RATE_I32, channels)
                            // An owned frame: no copy.
                            .map(|frame| frame.data.into_owned());
                    RoomSignal::RemoteAudio(RemoteAudio {
                        sid: Arc::from(publication.sid().to_string()),
                        user: identity_user(participant.identity().as_str()),
                        sound,
                        pcm: Box::pin(stream),
                    })
                }
            }
            RoomEvent::TrackSubscribed {
                track: RemoteTrack::Video(track),
                publication,
                participant,
            } => {
                let Some(source) = receive_video::source(&participant, &publication) else {
                    publication.set_subscribed(false);
                    continue;
                };
                let cryptor = room
                    .e2ee_manager()
                    .frame_cryptors()
                    .contains_key(&(participant.identity(), publication.sid()));
                match video.arrived(source, &publication, &track, cryptor) {
                    Some(signal) => RoomSignal::Video(signal),
                    None => continue,
                }
            }
            // The event lists only the speakers of the update at hand, not
            // everyone still speaking (G-610): the participants know.
            RoomEvent::ActiveSpeakersChanged { speakers } => {
                let named: Vec<_> = speakers.iter().map(|p| p.identity().to_string()).collect();
                RoomSignal::Speakers(flags.speakers(&named, speaking(&room)))
            }
            RoomEvent::E2eeStateChanged { participant, state } => {
                let (ok, name) = e2ee_state(state);
                RoomSignal::E2ee {
                    user: identity_user(participant.identity().as_str()),
                    ok,
                    state: name,
                }
            }
            RoomEvent::TrackUnsubscribed {
                track: RemoteTrack::Video(_),
                publication,
                ..
            } => RoomSignal::Video(VideoSignal::Ended {
                sid: Arc::from(publication.sid().to_string()),
            }),
            RoomEvent::TrackUnsubscribed { publication, .. } => RoomSignal::RemoteAudioEnded {
                sid: Arc::from(publication.sid().to_string()),
            },
            _ => continue,
        };
        if tx.send(signal).await.is_err() {
            return;
        }
    }
}

/// A camera or screen that its sender switched off or on.
pub(super) fn muted(publication: &RemoteTrackPublication, muted: bool) -> RoomSignal {
    RoomSignal::Video(VideoSignal::Muted {
        sid: Arc::from(publication.sid().to_string()),
        muted,
    })
}

/// The identity of every participant whose speaking flag is set.
pub(super) fn speaking(room: &Room) -> Vec<String> {
    let local = room.local_participant();
    let me = local.is_speaking().then(|| local.identity().to_string());
    room.remote_participants()
        .values()
        .filter(|p| p.is_speaking())
        .map(|p| p.identity().to_string())
        .chain(me)
        .collect()
}

/// Reads the participants' speaking flags, which the SDK keeps over a
/// reconnect although a "stopped" update sent meanwhile never came: a flag
/// from before it counts again once an update names its participant (G-610).
#[derive(Debug, Default)]
pub(super) struct SpeakingFlags {
    stale: Vec<String>,
}

impl SpeakingFlags {
    /// The room reconnected with these flags set.
    fn reconnected(&mut self, speaking: Vec<String>) {
        self.stale = speaking;
    }

    /// The users who speak after an update that names `named` as speaking
    /// and leaves the flags of `speaking` set.
    fn speakers(&mut self, named: &[String], speaking: Vec<String>) -> Vec<UserId> {
        self.stale
            .retain(|id| speaking.contains(id) && !named.contains(id));
        speaking
            .iter()
            .filter(|id| !self.stale.contains(id))
            .filter_map(|id| identity_user(id))
            .collect()
    }
}

/// A frame cryptor state as (healthy, name). Anything that says frames did
/// not decrypt or encrypt, or a key is missing, is not healthy.
pub(super) fn e2ee_state(state: EncryptionState) -> (bool, &'static str) {
    match state {
        EncryptionState::New => (true, "new"),
        EncryptionState::Ok => (true, "ok"),
        EncryptionState::KeyRatcheted => (true, "key_ratcheted"),
        EncryptionState::EncryptionFailed => (false, "encryption_failed"),
        EncryptionState::DecryptionFailed => (false, "decryption_failed"),
        EncryptionState::MissingKey => (false, "missing_key"),
        EncryptionState::InternalError => (false, "internal_error"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_speaking_flag_from_before_a_reconnect_counts_once_named_again() {
        let ids = |users: &[i64]| -> Vec<String> {
            users.iter().map(|u| format!("user-{u}:join")).collect()
        };
        let users = |set: Vec<UserId>| -> Vec<i64> { set.into_iter().map(|u| u.get()).collect() };
        let mut flags = SpeakingFlags::default();
        assert_eq!(users(flags.speakers(&ids(&[2]), ids(&[2, 3]))), [2, 3]);
        // 2 and 3 were speaking when the connection dropped.
        flags.reconnected(ids(&[2, 3]));
        assert_eq!(users(flags.speakers(&ids(&[4]), ids(&[2, 3, 4]))), [4]);
        assert_eq!(users(flags.speakers(&ids(&[3]), ids(&[2, 3, 4]))), [3, 4]);
        // 2 is reported silent, then speaks.
        assert_eq!(users(flags.speakers(&[], ids(&[3]))), [3]);
        assert_eq!(users(flags.speakers(&ids(&[2]), ids(&[2, 3]))), [2, 3]);
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;

    #[test]
    fn failed_cryptor_states_are_not_healthy() {
        for (state, healthy) in [
            (EncryptionState::New, true),
            (EncryptionState::Ok, true),
            (EncryptionState::KeyRatcheted, true),
            (EncryptionState::EncryptionFailed, false),
            (EncryptionState::DecryptionFailed, false),
            (EncryptionState::MissingKey, false),
            (EncryptionState::InternalError, false),
        ] {
            assert_eq!(e2ee_state(state).0, healthy, "{state:?}");
        }
    }
}
