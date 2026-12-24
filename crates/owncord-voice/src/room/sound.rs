//! The sounds of others in a LiveKit room (their microphones, a shared
//! screen's sound, music): which ones there are, and which of them are
//! received.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::StreamExt;
use livekit::e2ee::EncryptionType;
use livekit::prelude::{
    RemoteParticipant, RemoteTrack, RemoteTrackPublication, TrackKind, TrackSource,
};
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use owncord_proto::UserId;
use owncord_voice_api::{SharedSound, SoundSource};
use tokio::task::AbortHandle;

use super::newest::{Candidate, Candidates, Turn};
use super::{RemoteAudio, RoomSignal, identity_user};
use crate::audio::{SAMPLE_RATE, Sound};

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

/// Which sound a publication of this kind, source and name is.
fn sound(kind: TrackKind, source: TrackSource, name: &str) -> Option<Sound> {
    match source {
        _ if kind != TrackKind::Audio => None,
        TrackSource::Microphone => Some(Sound::Voice),
        TrackSource::ScreenshareAudio if name == MUSIC_TRACK => {
            Some(Sound::Shared(SharedSound::Music))
        }
        TrackSource::ScreenshareAudio => Some(Sound::Shared(SharedSound::Stream)),
        _ => None,
    }
}

/// A user and one of their sounds.
type Source = (UserId, Sound);

/// The source of a publication, when it is a user's microphone or shared
/// sound.
pub(super) fn source(
    participant: &RemoteParticipant,
    publication: &RemoteTrackPublication,
) -> Option<Source> {
    let sound = sound(
        publication.kind(),
        publication.source(),
        &publication.name(),
    )?;
    Some((identity_user(participant.identity().as_str())?, sound))
}

/// How long after the last change every track's setting is sent once more
/// (G-641).
const SETTLED_AFTER: Duration = Duration::from_millis(300);

/// The sounds of a room. The engine changes what is wanted while the room's
/// event forwarder meets new publications, so both apply it under one lock.
/// Applying is synchronous.
#[derive(Default)]
pub(super) struct SoundReceiver(Arc<Mutex<Receiving>>);

#[derive(Default)]
struct Receiving {
    /// The shared sounds to receive. A microphone always is.
    wanted: WantedSounds,
    published: BTreeMap<Source, Candidates<RemoteTrackPublication>>,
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
    fn wants(&self, (user, sound): Source) -> bool {
        shared((user, sound)).is_none_or(|source| self.wanted.contains(&source))
    }

    /// Every shared sound there is now.
    fn shared(&self) -> RoomSignal {
        RoomSignal::SharedSounds(self.published.keys().copied().filter_map(shared).collect())
    }
}

fn shared((user, sound): Source) -> Option<SoundSource> {
    match sound {
        Sound::Voice => None,
        Sound::Shared(sound) => Some(SoundSource { user, sound }),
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
        for (source, candidates) in &receiving.published {
            let Some((source, newest)) = shared(*source).zip(candidates.newest()) else {
                continue;
            };
            let now = receiving.wanted.contains(&source);
            if now != old.contains(&source) {
                settle |= matches!(apply(now, &newest.publication), Step::Play(_));
            }
        }
        if settle {
            self.settle(&mut receiving);
        }
    }

    /// Takes in a new publication. The answer is every shared sound there is
    /// now, or that a microphone is refused.
    pub(super) fn meet(
        &self,
        source: Source,
        participant: &RemoteParticipant,
        publication: &RemoteTrackPublication,
    ) -> Option<RoomSignal> {
        let mut receiving = self.lock();
        let encrypted = publication.encryption_type() == EncryptionType::Gcm;
        let turn = receiving
            .published
            .entry(source)
            .or_default()
            .meet(Candidate {
                sid: publication.sid().to_string(),
                joined_at: participant.joined_at(),
                encrypted,
                arrived: false,
                publication: publication.clone(),
            });
        self.hand_over(&mut receiving, source, turn);
        if source.1 != Sound::Voice {
            return Some(receiving.shared());
        }
        let user = Some(source.0);
        (!encrypted).then_some(RoomSignal::RemoteAudioRefused { user })
    }

    /// A publication ended. The answer is every shared sound that is left,
    /// when that changed, or the older one that is played instead.
    pub(super) fn gone(
        &self,
        source: Source,
        publication: &RemoteTrackPublication,
    ) -> Option<RoomSignal> {
        let mut receiving = self.lock();
        let candidates = receiving.published.get_mut(&source)?;
        let turn = candidates.gone(publication.sid().as_str());
        if candidates.is_empty() {
            receiving.published.remove(&source);
            return (source.1 != Sound::Voice).then(|| receiving.shared());
        }
        self.hand_over(&mut receiving, source, turn)
    }

    /// A track arrives that is not encrypted: no longer received. The answer
    /// is the older one that is played instead.
    pub(super) fn refused(
        &self,
        source: Source,
        publication: &RemoteTrackPublication,
    ) -> Option<RoomSignal> {
        let mut receiving = self.lock();
        give_up(publication);
        let candidates = receiving.published.get_mut(&source)?;
        let turn = candidates.refuse(publication.sid().as_str());
        self.hand_over(&mut receiving, source, turn)
    }

    /// A track arrives, to be played: not one that a newer one replaced
    /// meanwhile. That one is paused, and so is one that is no longer
    /// wanted, as both may be played later.
    pub(super) fn arrived(
        &self,
        source: Source,
        publication: &RemoteTrackPublication,
    ) -> Option<RoomSignal> {
        let mut receiving = self.lock();
        let sid = publication.sid();
        let candidates = receiving.published.get_mut(&source)?;
        candidates.arrived(sid.as_str());
        let newest = candidates.is_newest(sid.as_str());
        // The media server sends a new track without being told to.
        if !(newest && source.1 == Sound::Voice)
            && let Step::Play(_) = apply(newest && receiving.wants(source), publication)
        {
            self.settle(&mut receiving);
        }
        newest.then(|| play(source, publication)).flatten()
    }

    /// Has another publication of `source` received than before. The answer
    /// plays it, when its track is here already.
    fn hand_over(
        &self,
        receiving: &mut Receiving,
        source: Source,
        turn: Turn<RemoteTrackPublication>,
    ) -> Option<RoomSignal> {
        // Paused, not unsubscribed: it may be the newest again (G-643).
        let mut settle = turn
            .old
            .is_some_and(|old| matches!(apply(false, &old.publication), Step::Play(_)));
        let new = turn.new.and_then(|new| {
            let step = apply(receiving.wants(source), &new.publication);
            settle |= matches!(step, Step::Play(_));
            if step == Step::Refuse && source.1 != Sound::Voice {
                tracing::warn!("a shared sound is not end-to-end encrypted: not played");
            }
            new.arrived.then(|| play(source, &new.publication))?
        });
        if settle {
            self.settle(receiving);
        }
        new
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
            for publication in receiving.published.values().flat_map(Candidates::iter) {
                send_setting(publication);
            }
        });
        if let Some(old) = receiving.settle.replace(settle.abort_handle()) {
            old.abort();
        }
    }
}

/// The sample rate as libwebrtc's stream takes it.
#[expect(clippy::cast_possible_wrap, reason = "48 000 fits i32")]
const SAMPLE_RATE_I32: i32 = SAMPLE_RATE as i32;

/// The decoded audio of a track that is here.
fn play((user, sound): Source, publication: &RemoteTrackPublication) -> Option<RoomSignal> {
    let Some(RemoteTrack::Audio(track)) = publication.track() else {
        return None;
    };
    let channels = if sound.channels() == 2 { 2 } else { 1 };
    let stream = NativeAudioStream::new(track.rtc_track(), SAMPLE_RATE_I32, channels)
        // An owned frame: no copy.
        .map(|frame| frame.data.into_owned());
    Some(RoomSignal::RemoteAudio(RemoteAudio {
        sid: Arc::from(publication.sid().to_string()),
        user,
        sound,
        pcm: Box::pin(stream),
    }))
}

/// Tells the media server whether to send this track, as the track itself is
/// set. The SDK has one message for every setting; a sound has no size.
fn send_setting(publication: &RemoteTrackPublication) {
    publication.update_video_dimensions(publication.dimension());
}

/// Stops receiving a publication for good (G-643).
fn give_up(publication: &RemoteTrackPublication) {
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
        let music = Some(Sound::Shared(SharedSound::Music));
        let stream = Some(Sound::Shared(SharedSound::Stream));
        for (kind, source, name, want) in [
            (Audio, ScreenshareAudio, "music", music),
            (Audio, ScreenshareAudio, "", stream),
            (Audio, ScreenshareAudio, "screen", stream),
            (Audio, Microphone, "music", Some(Sound::Voice)),
            (Video, Microphone, "", None),
            (Video, Screenshare, "music", None),
        ] {
            assert_eq!(sound(kind, source, name), want, "{source:?} {name}");
        }
    }
}
