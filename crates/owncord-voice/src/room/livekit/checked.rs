//! What may be subscribed and published: only tracks encrypted with this
//! room's scheme play, and only checked publications take captured media
//! (E2E-5).

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use livekit::e2ee::EncryptionType;
use livekit::e2ee::key_provider::KeyProvider;
use livekit::options::TrackPublishOptions;
use livekit::prelude::{
    LocalTrack, RemoteParticipant, RemoteTrackPublication, Room, TrackSid, TrackSource,
};

use super::super::{
    PublishFailed, Rights, RoomSignal, identity_user, receive_sound, receive_video,
};
use super::{CLOSE_TIMEOUT, PUBLISH_TIMEOUT, Receivers, SendSlot, use_slot};

/// The publications of this client that may take captured media: those known
/// to encrypt with the call's send slot (E2E-5). The SDK publishes a track
/// again after a full reconnect, under a new id, so nothing reaches that new
/// sender before it was checked too.
#[derive(Clone, Default)]
pub(in crate::room) struct Checked(Arc<Mutex<Publications>>);

#[derive(Default)]
pub(super) struct Publications {
    checked: HashSet<TrackSid>,
    /// Those their owner ended. One ended while the SDK was publishing its
    /// track again comes back under a new id, and ends once it has.
    withdrawn: HashSet<TrackSid>,
}

impl Checked {
    fn all(&self) -> MutexGuard<'_, Publications> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn add(&self, publication: TrackSid) {
        self.all().checked.insert(publication);
    }

    pub(super) fn remove(&self, publication: &TrackSid) {
        self.all().checked.remove(publication);
    }

    pub(in crate::room) fn contains(&self, publication: &TrackSid) -> bool {
        self.all().checked.contains(publication)
    }

    fn withdraw(&self, publication: TrackSid) {
        let mut all = self.all();
        all.checked.remove(&publication);
        all.withdrawn.insert(publication);
    }

    /// Whether the owner of a track that was published again, as `now`,
    /// ended it on the way. The SDK gives the track its new id a little
    /// before it says so.
    pub(super) fn ended_meanwhile(&self, before: &TrackSid, now: &TrackSid) -> bool {
        let withdrawn = &self.all().withdrawn;
        withdrawn.contains(before) || withdrawn.contains(now)
    }
}

/// `CAMERA`, `MICROPHONE`, `SCREEN_SHARE` and `SCREEN_SHARE_AUDIO` of LiveKit's `TrackSource`
/// (`livekit_models.proto`).
pub(super) const CAMERA_SOURCE: i32 = 1;

pub(super) const MICROPHONE_SOURCE: i32 = 2;

pub(super) const SCREEN_SOURCE: i32 = 3;

pub(super) const SCREEN_SOUND_SOURCE: i32 = 4;

/// What a participant with this permission may publish: an empty source list
/// means every source (LiveKit's rule).
pub(super) fn rights(can_publish: bool, sources: &[i32]) -> Rights {
    let allowed = |source| can_publish && (sources.is_empty() || sources.contains(&source));
    Rights {
        microphone: allowed(MICROPHONE_SOURCE),
        camera: allowed(CAMERA_SOURCE),
        screen: allowed(SCREEN_SOURCE),
        shared_sound: allowed(SCREEN_SOUND_SOURCE),
    }
}

/// Asks for a published track when this client plays or shows it: a
/// microphone, or a camera, screen or shared sound it wants. One that is not
/// encrypted is refused. The signal says so, or which sounds are shared now.
pub(super) fn subscribe(
    participant: &RemoteParticipant,
    publication: &RemoteTrackPublication,
    receivers: &Receivers,
) -> Option<RoomSignal> {
    let Receivers { video, sounds } = receivers;
    if let Some(source) = receive_sound::source(participant, publication) {
        return Some(RoomSignal::SharedSounds(sounds.meet(source, publication)));
    }
    if let Some(source) = receive_video::source(participant, publication) {
        return video.meet(source, publication).map(RoomSignal::Video);
    }
    if publication.source() != TrackSource::Microphone {
        return None;
    }
    if publication.encryption_type() != EncryptionType::Gcm {
        return Some(RoomSignal::RemoteAudioRefused {
            user: identity_user(participant.identity().as_str()),
        });
    }
    publication.set_subscribed(true);
    None
}

/// Asks once more for every track that was asked for and does not arrive.
/// The SDK shows the publications of a new session before it can send on it,
/// so what [`subscribe`] asked meanwhile went to the old one (G-861). For a
/// track that is on its way the media server takes the second request as
/// nothing new.
pub(super) fn ask_again(room: &Room) {
    for participant in room.remote_participants().into_values() {
        for publication in participant.track_publications().into_values() {
            if publication.is_desired() && !publication.is_subscribed() {
                publication.set_subscribed(true);
            }
        }
    }
}

/// Ends a publication for its owner; nothing captured reaches it any more.
pub(in crate::room) async fn withdraw(room: &Room, checked: &Checked, publication: TrackSid) {
    checked.withdraw(publication.clone());
    unpublish(room, &publication).await;
}

/// Ends a publication of this client, bounded in time.
pub(super) async fn unpublish(room: &Room, publication: &TrackSid) {
    let participant = room.local_participant();
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, participant.unpublish_track(publication)).await;
}

/// Publishes `track` and hands it back once its sender uses the call's send
/// slot and the media server took it encrypted.
pub(super) async fn publish(
    room: &Room,
    provider: &KeyProvider,
    send: &SendSlot,
    checked: &Checked,
    track: LocalTrack,
    options: TrackPublishOptions,
) -> Result<(), PublishFailed> {
    let published = tokio::time::timeout(
        PUBLISH_TIMEOUT,
        room.local_participant().publish_track(track, options),
    )
    .await;
    let Ok(Ok(publication)) = published else {
        return Err(PublishFailed);
    };
    // The sender cryptor was made inside `publish_track` at key index 0
    // (G-057): set the call's send slot on it before anything captured
    // reaches the source (E2E-5).
    send.apply(None, |slot| use_slot(room, provider, slot));
    if publication.encryption_type() == EncryptionType::None {
        // Never send media the server took unencrypted.
        unpublish(room, &publication.sid()).await;
        return Err(PublishFailed);
    }
    checked.add(publication.sid());
    Ok(())
}

/// What to do with a subscribed remote track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::room) enum Subscription {
    Play,
    Refuse,
}

/// Plays (or shows) a remote track only when the publisher encrypted it
/// with the scheme this room's key provider uses (`EncryptionType::Gcm`)
/// and the SDK holds a receiver frame cryptor for it, which is what decrypts
/// its frames (`cryptor`: the SDK's frame cryptor table has an entry for
/// this participant and publication). A publication the server relays in
/// the clear, one under another scheme, or one without a cryptor is left
/// unsubscribed (E2E-5).
pub(in crate::room) fn classify_subscription(
    encryption: EncryptionType,
    cryptor: bool,
) -> Subscription {
    if encryption == EncryptionType::Gcm && cryptor {
        Subscription::Play
    } else {
        Subscription::Refuse
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Edge case: a track ended while the SDK publishes it again.
    #[test]
    fn a_track_ended_while_it_is_published_again_is_known() {
        let sid = |s: &str| TrackSid::try_from(s.to_owned()).unwrap();
        let (old, new) = (sid("TR_a"), sid("TR_b"));
        let checked = Checked::default();
        checked.add(old.clone());
        assert!(!checked.ended_meanwhile(&old, &new));
        // It had its old id, or already the new one.
        for ended in [&old, &new] {
            let checked = Checked::default();
            checked.add(ended.clone());
            checked.withdraw(ended.clone());
            assert!(!checked.contains(ended));
            assert!(checked.ended_meanwhile(&old, &new));
        }
    }

    #[test]
    fn only_checked_publications_take_captured_media() {
        let sid = |s: &str| TrackSid::try_from(s.to_owned()).unwrap();
        let checked = Checked::default();
        assert!(!checked.contains(&sid("TR_a")));
        checked.add(sid("TR_a"));
        // The camera's, beside the microphone's.
        checked.add(sid("TR_c"));
        assert!(checked.contains(&sid("TR_a")) && checked.contains(&sid("TR_c")));
        // Published again after a reconnect, not checked yet.
        checked.remove(&sid("TR_a"));
        assert!(!checked.contains(&sid("TR_b")));
        checked.add(sid("TR_b"));
        assert!(checked.contains(&sid("TR_b")) && !checked.contains(&sid("TR_a")));
        assert!(checked.contains(&sid("TR_c")));
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;

    #[test]
    fn only_a_publication_with_our_scheme_and_a_cryptor_plays() {
        use Subscription::{Play, Refuse};
        for (encryption, cryptor, want) in [
            (EncryptionType::Gcm, true, Play),
            (EncryptionType::Gcm, false, Refuse),
            (EncryptionType::None, true, Refuse),
            (EncryptionType::None, false, Refuse),
            (EncryptionType::Custom, true, Refuse),
            (EncryptionType::Custom, false, Refuse),
        ] {
            assert_eq!(
                classify_subscription(encryption, cryptor),
                want,
                "{encryption:?} cryptor={cryptor}"
            );
        }
    }

    #[test]
    fn a_source_needs_the_right_to_publish_it() {
        for (publish, sources, microphone, camera, screen, shared_sound) in [
            (true, &[][..], true, true, true, true),
            (true, &[MICROPHONE_SOURCE][..], true, false, false, false),
            (
                true,
                &[CAMERA_SOURCE, SCREEN_SOURCE][..],
                false,
                true,
                true,
                false,
            ),
            (true, &[SCREEN_SOURCE][..], false, false, true, false),
            (
                true,
                &[SCREEN_SOURCE, SCREEN_SOUND_SOURCE][..],
                false,
                false,
                true,
                true,
            ),
            (false, &[][..], false, false, false, false),
            (
                false,
                &[MICROPHONE_SOURCE, SCREEN_SOUND_SOURCE][..],
                false,
                false,
                false,
                false,
            ),
        ] {
            let want = Rights {
                microphone,
                camera,
                screen,
                shared_sound,
            };
            assert_eq!(rights(publish, sources), want, "{publish} {sources:?}");
        }
    }
}
