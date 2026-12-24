//! The remote microphones of a LiveKit room: one of each user is received.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use livekit::prelude::{RemoteParticipant, RemoteTrackPublication, TrackKind, TrackSource};
use owncord_proto::UserId;

use super::identity_user;
use super::sound::give_up;

/// The user whose microphone a publication is.
pub(super) fn source(
    participant: &RemoteParticipant,
    publication: &RemoteTrackPublication,
) -> Option<UserId> {
    if publication.kind() != TrackKind::Audio || publication.source() != TrackSource::Microphone {
        return None;
    }
    identity_user(participant.identity().as_str())
}

/// The newest microphone of each user.
#[derive(Default)]
pub(super) struct Microphones(Mutex<HashMap<UserId, Newest>>);

struct Newest {
    /// When its participant joined: after a crash the earlier one of the
    /// same user can still be listed.
    joined_at: i64,
    publication: RemoteTrackPublication,
}

impl Microphones {
    fn lock(&self) -> MutexGuard<'_, HashMap<UserId, Newest>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes in a new publication, in place of an older one of the same
    /// user. False: the one there stays.
    pub(super) fn meet(
        &self,
        user: UserId,
        participant: &RemoteParticipant,
        publication: &RemoteTrackPublication,
    ) -> bool {
        let mut newest = self.lock();
        let joined_at = participant.joined_at();
        if newest.get(&user).is_some_and(|n| n.joined_at > joined_at) {
            return false;
        }
        let publication = publication.clone();
        let sid = publication.sid();
        let old = newest.insert(
            user,
            Newest {
                joined_at,
                publication,
            },
        );
        if let Some(old) = old.filter(|old| old.publication.sid() != sid) {
            give_up(&old.publication);
        }
        true
    }

    /// A publication ended.
    pub(super) fn gone(&self, user: UserId, publication: &RemoteTrackPublication) {
        let mut newest = self.lock();
        if is_newest(&newest, user, publication) {
            newest.remove(&user);
        }
    }

    /// A track arrives. Whether to play it: not one that was replaced
    /// meanwhile.
    pub(super) fn arrived(&self, user: UserId, publication: &RemoteTrackPublication) -> bool {
        let play = is_newest(&self.lock(), user, publication);
        if !play {
            give_up(publication);
        }
        play
    }
}

fn is_newest(
    newest: &HashMap<UserId, Newest>,
    user: UserId,
    publication: &RemoteTrackPublication,
) -> bool {
    let of_user = newest.get(&user);
    of_user.is_some_and(|n| n.publication.sid() == publication.sid())
}
