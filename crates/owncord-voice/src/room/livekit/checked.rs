//! What may be subscribed and published: only tracks encrypted with this
//! room's scheme play, and only checked publications take captured media
//! (E2E-5).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use livekit::e2ee::EncryptionType;
use livekit::e2ee::manager::E2eeManager;
use livekit::options::TrackPublishOptions;
use livekit::prelude::{
    LocalTrack, LocalTrackPublication, RemoteParticipant, RemoteTrackPublication, Room, TrackSid,
};

use super::super::{PublishFailed, Rights, RoomSignal, receive_sound, receive_video};
use super::{CLOSE_TIMEOUT, PUBLISH_TIMEOUT, Receivers};

/// Which of this client's tracks may take captured media: those whose publish
/// is known to be encrypted (E2E-5). The SDK publishes a track again after a
/// full reconnect, so nothing reaches that new sender before it was checked
/// too. Goes by the tracks' own ids and the SDK's count of publishes: the ids
/// the server gives can repeat.
#[derive(Clone, Default)]
pub(in crate::room) struct Checked(Arc<Mutex<Publications>>);

#[derive(Default)]
pub(super) struct Publications {
    /// The checked publish of each track.
    checked: HashMap<String, u64>,
    /// Tracks their owner ended. One ended while the SDK was publishing it
    /// again comes back, and ends once it has.
    withdrawn: HashSet<String>,
    /// No track may, for now.
    held: bool,
}

impl Checked {
    fn all(&self) -> MutexGuard<'_, Publications> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, track: String, publish: u64) {
        self.all().checked.insert(track, publish);
    }

    /// Whether `track` may take media while `publish` is the one that sends
    /// it encrypted.
    fn contains(&self, track: &str, publish: Option<u64>) -> bool {
        let all = self.all();
        publish.is_some()
            && !all.held
            && all.checked.get(track).copied() == publish
            && !all.withdrawn.contains(track)
    }

    fn withdraw(&self, track: String) {
        self.all().withdrawn.insert(track);
    }

    pub(super) fn hold(&self, hold: bool) {
        self.all().held = hold;
    }

    pub(super) fn is_withdrawn(&self, track: &str) -> bool {
        self.all().withdrawn.contains(track)
    }
}

/// What stands before one track's source.
pub(in crate::room) struct Gate {
    track: String,
    checked: Checked,
    e2ee: E2eeManager,
}

impl Gate {
    pub(in crate::room) fn new(room: &Room, checked: Checked, track: String) -> Self {
        let e2ee = room.e2ee_manager().clone();
        Self {
            track,
            checked,
            e2ee,
        }
    }

    /// Whether captured media may go to the source now.
    pub(in crate::room) fn is_open(&self) -> bool {
        self.checked
            .contains(&self.track, self.e2ee.sent_encrypted(&self.track))
    }

    /// Closes it for good, for the track's owner.
    fn close(&self) {
        self.checked.withdraw(self.track.clone());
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

/// Asks for a published track when this client plays or shows it: a user's
/// microphone, or a camera, screen or shared sound it wants. One that is not
/// encrypted is refused. The signal says so, or which sounds are shared now.
pub(super) fn subscribe(
    participant: &RemoteParticipant,
    publication: &RemoteTrackPublication,
    receivers: &Receivers,
) -> Option<RoomSignal> {
    let Receivers { video, sounds } = receivers;
    if let Some(source) = receive_sound::source(participant, publication) {
        return sounds.meet(source, participant, publication);
    }
    let source = receive_video::source(participant, publication)?;
    let signal = video.meet(source, participant, publication);
    signal.map(RoomSignal::Video)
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
pub(in crate::room) async fn withdraw(room: &Room, gate: &Gate, publication: TrackSid) {
    gate.close();
    unpublish(room, &publication).await;
}

/// Ends a publication of this client, bounded in time.
pub(super) async fn unpublish(room: &Room, publication: &TrackSid) {
    let participant = room.local_participant();
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, participant.unpublish_track(publication)).await;
}

/// Takes a publication of this client, by the SDK or by [`publish`], when the
/// media server took it encrypted and it is sent encrypted. The patched SDK
/// encrypts every sender, with the call's send slot, before this is asked.
pub(super) fn check(room: &Room, checked: &Checked, publication: &LocalTrackPublication) -> bool {
    let Some(track) = publication.track().map(|t| t.rtc_track().id()) else {
        return false;
    };
    let Some(publish) = room.e2ee_manager().sent_encrypted(&track) else {
        tracing::warn!(target: "owncord_voice", "an own track has no frame cryptor: not sent");
        return false;
    };
    let encrypted = publication.encryption_type() != EncryptionType::None;
    if encrypted {
        checked.add(track, publish);
    }
    encrypted
}

/// Publishes `track`; done once it passed the [`check`].
pub(super) async fn publish(
    room: &Room,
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
    if !check(room, checked, &publication) {
        // Never send media the server took unencrypted.
        unpublish(room, &publication.sid()).await;
        return Err(PublishFailed);
    }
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
        let checked = Checked::default();
        checked.add("mic".into(), 1);
        assert!(!checked.is_withdrawn("mic"));
        checked.withdraw("mic".into());
        assert!(checked.is_withdrawn("mic") && !checked.contains("mic", Some(1)));
        // The news of the new publish comes before the owner's end is done.
        checked.add("mic".into(), 2);
        assert!(checked.is_withdrawn("mic") && !checked.contains("mic", Some(2)));
    }

    #[test]
    fn only_checked_publishes_take_captured_media() {
        let checked = Checked::default();
        assert!(!checked.contains("mic", Some(1)));
        checked.add("mic".into(), 1);
        assert!(checked.contains("mic", Some(1)));
        // One track's check says nothing about another, whatever ids the
        // server gave their publications.
        assert!(!checked.contains("camera", Some(2)));
        checked.add("camera".into(), 2);
        // Not sent now, then published again after a reconnect: not checked
        // yet.
        assert!(!checked.contains("mic", None));
        assert!(!checked.contains("mic", Some(3)));
        checked.add("mic".into(), 3);
        assert!(checked.contains("mic", Some(3)));
        assert!(checked.contains("camera", Some(2)));
        // No key to send with, then there is.
        checked.hold(true);
        assert!(!checked.contains("mic", Some(3)));
        checked.hold(false);
        assert!(checked.contains("mic", Some(3)));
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
