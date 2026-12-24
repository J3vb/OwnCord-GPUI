//! The sounds others share in a LiveKit room (a shared screen's sound,
//! music): which ones there are, and which of them are received.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use livekit::e2ee::EncryptionType;
use livekit::prelude::{RemoteParticipant, RemoteTrackPublication, TrackKind, TrackSource};
use owncord_voice_api::{SharedSound, SoundSource};
use tokio::task::AbortHandle;

use super::identity_user;

/// The name of a music track. Music and a screen's sound have the same
/// LiveKit source; the name tells them apart, in every client.
pub(super) const MUSIC_TRACK: &str = "music";

/// The name of a track with the sound of a screen.
const SCREEN_TRACK: &str = "screen_share_audio";

/// The name others know a shared sound's track by.
pub(super) fn track_name(sound: SharedSound) -> &'static str {
    match sound {
        SharedSound::Stream => SCREEN_TRACK,
        SharedSound::Music => MUSIC_TRACK,
    }
}

/// The sounds to receive.
pub(crate) type WantedSounds = HashSet<SoundSource>;

/// What to do with one publication.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Nothing to change now.
    Leave,
    /// Wanted, but not encrypted with the call's scheme: not received, or
    /// no longer (E2E-5).
    Refuse,
    Subscribe,
    /// It arrives: play it, or pause it at the media server.
    Play(bool),
}

fn step(wanted: bool, encryption: EncryptionType, subscribed: bool, arrives: bool) -> Step {
    match (wanted, subscribed, arrives) {
        (true, ..) if encryption != EncryptionType::Gcm => Step::Refuse,
        // Paused, not unsubscribed: the SDK never reports a track again
        // that was unsubscribed once (G-643).
        (_, _, true) => Step::Play(wanted),
        (true, false, false) => Step::Subscribe,
        _ => Step::Leave,
    }
}

/// Which shared sound a publication of this kind, source and name is.
fn shared(kind: TrackKind, source: TrackSource, name: &str) -> Option<SharedSound> {
    if kind != TrackKind::Audio || source != TrackSource::ScreenshareAudio {
        return None;
    }
    Some(if name == MUSIC_TRACK {
        SharedSound::Music
    } else {
        SharedSound::Stream
    })
}

/// The source of a publication, when it is a user's shared sound.
pub(super) fn source(
    participant: &RemoteParticipant,
    publication: &RemoteTrackPublication,
) -> Option<SoundSource> {
    let sound = shared(
        publication.kind(),
        publication.source(),
        &publication.name(),
    )?;
    let user = identity_user(participant.identity().as_str())?;
    Some(SoundSource { user, sound })
}

/// How long after the last change every track's setting is sent once more
/// (G-641).
const SETTLED_AFTER: Duration = Duration::from_millis(300);

/// The shared sounds of a room. The engine changes what is wanted while the
/// room's event forwarder meets new publications, so both apply it under one
/// lock. Applying is synchronous.
#[derive(Default)]
pub(super) struct SoundReceiver(Arc<Mutex<Receiving>>);

#[derive(Default)]
struct Receiving {
    wanted: WantedSounds,
    /// The newest publication of each source.
    published: BTreeMap<SoundSource, RemoteTrackPublication>,
    /// Sends the settings once more.
    settle: Option<AbortHandle>,
}

impl Drop for Receiving {
    fn drop(&mut self) {
        if let Some(settle) = &self.settle {
            settle.abort();
        }
    }
}

impl Receiving {
    fn is_newest(&self, source: SoundSource, publication: &RemoteTrackPublication) -> bool {
        let newest = self.published.get(&source);
        newest.is_some_and(|p| p.sid() == publication.sid())
    }

    fn sources(&self) -> Vec<SoundSource> {
        self.published.keys().copied().collect()
    }
}

impl SoundReceiver {
    fn lock(&self) -> MutexGuard<'_, Receiving> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Receives exactly `wanted` from now on.
    pub(super) fn want(&self, wanted: WantedSounds) {
        let mut receiving = self.lock();
        let old = std::mem::replace(&mut receiving.wanted, wanted);
        let mut settle = false;
        for (source, publication) in &receiving.published {
            let now = receiving.wanted.contains(source);
            if now != old.contains(source) {
                settle |= matches!(apply(now, publication), Step::Play(_));
            }
        }
        if settle {
            self.settle(&mut receiving);
        }
    }

    /// Takes in a new publication, in place of an older one of the same
    /// source. The answer is every shared sound there is now.
    pub(super) fn meet(
        &self,
        source: SoundSource,
        publication: &RemoteTrackPublication,
    ) -> Vec<SoundSource> {
        let mut receiving = self.lock();
        let old = receiving.published.insert(source, publication.clone());
        if let Some(old) = old.filter(|old| old.sid() != publication.sid()) {
            give_up(&old);
        }
        if apply(receiving.wanted.contains(&source), publication) == Step::Refuse {
            tracing::warn!("a shared sound is not end-to-end encrypted: not played");
        }
        receiving.sources()
    }

    /// A publication ended. The answer is every shared sound that is left,
    /// when that changed.
    pub(super) fn gone(
        &self,
        source: SoundSource,
        publication: &RemoteTrackPublication,
    ) -> Option<Vec<SoundSource>> {
        let mut receiving = self.lock();
        if !receiving.is_newest(source, publication) {
            return None;
        }
        receiving.published.remove(&source);
        Some(receiving.sources())
    }

    /// A track arrives. Whether to play it: not one that was replaced
    /// meanwhile. One that is no longer wanted is paused, as it may be
    /// wanted again.
    pub(super) fn arrived(
        &self,
        source: SoundSource,
        publication: &RemoteTrackPublication,
    ) -> bool {
        let mut receiving = self.lock();
        if !receiving.is_newest(source, publication) {
            give_up(publication);
            return false;
        }
        if let Step::Play(_) = apply(receiving.wanted.contains(&source), publication) {
            self.settle(&mut receiving);
        }
        true
    }

    /// Sends what every track is set to once more when nothing changed for a
    /// while: the SDK sends each setting from a task of its own, so an older
    /// one can reach the media server last (G-641).
    fn settle(&self, receiving: &mut Receiving) {
        let state = Arc::downgrade(&self.0);
        let settle = tokio::spawn(async move {
            tokio::time::sleep(SETTLED_AFTER).await;
            let Some(state) = state.upgrade() else { return };
            let receiving = state.lock().unwrap_or_else(PoisonError::into_inner);
            for publication in receiving.published.values() {
                send_setting(publication);
            }
        });
        if let Some(old) = receiving.settle.replace(settle.abort_handle()) {
            old.abort();
        }
    }
}

/// Tells the media server whether to send this track, as the track itself is
/// set. The SDK has one message for every setting; a sound has no size.
fn send_setting(publication: &RemoteTrackPublication) {
    publication.update_video_dimensions(publication.dimension());
}

/// Stops receiving a publication for good (G-643).
pub(super) fn give_up(publication: &RemoteTrackPublication) {
    if let Some(track) = publication.track() {
        track.disable();
    }
    publication.set_subscribed(false);
}

/// Carries out the [`Step`] for one publication, and says which it was.
fn apply(wanted: bool, publication: &RemoteTrackPublication) -> Step {
    let step = step(
        wanted,
        publication.encryption_type(),
        publication.is_desired(),
        publication.is_subscribed(),
    );
    match step {
        Step::Leave => {}
        Step::Refuse => {
            if publication.is_desired() {
                give_up(publication);
            }
        }
        Step::Subscribe => publication.set_subscribed(true),
        Step::Play(on) => {
            let Some(track) = publication.track() else {
                return Step::Leave;
            };
            if on {
                track.enable();
            } else {
                track.disable();
            }
            send_setting(publication);
        }
    }
    step
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_wanted_and_encrypted_sound_is_received() {
        use EncryptionType::{Custom, Gcm, None as Clear};
        for (wanted, encryption, subscribed, arrives, want) in [
            (false, Gcm, false, false, Step::Leave),
            (false, Clear, false, false, Step::Leave),
            (false, Gcm, true, false, Step::Leave),
            (false, Gcm, true, true, Step::Play(false)),
            (true, Clear, false, false, Step::Refuse),
            (true, Custom, true, true, Step::Refuse),
            (true, Gcm, false, false, Step::Subscribe),
            (true, Gcm, true, false, Step::Leave),
            (true, Gcm, true, true, Step::Play(true)),
        ] {
            assert_eq!(
                step(wanted, encryption, subscribed, arrives),
                want,
                "{wanted} {encryption:?} subscribed={subscribed} arrives={arrives}"
            );
        }
    }

    #[test]
    fn the_track_s_name_tells_music_from_a_screen_s_sound() {
        use TrackKind::{Audio, Video};
        use TrackSource::{Microphone, Screenshare, ScreenshareAudio};
        for (kind, source, name, want) in [
            (Audio, ScreenshareAudio, "music", Some(SharedSound::Music)),
            (Audio, ScreenshareAudio, "", Some(SharedSound::Stream)),
            (Audio, ScreenshareAudio, "screen", Some(SharedSound::Stream)),
            (Audio, Microphone, "music", None),
            (Video, Screenshare, "music", None),
        ] {
            assert_eq!(shared(kind, source, name), want, "{source:?} {name}");
        }
    }
}
