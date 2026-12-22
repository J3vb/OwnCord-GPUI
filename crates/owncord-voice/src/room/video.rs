//! Remote cameras and screens of a LiveKit room: which ones are received,
//! in what size, and their decoded frames.

use std::collections::HashMap;
use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures_util::Stream;
use livekit::Room;
use livekit::e2ee::EncryptionType;
use livekit::prelude::{
    RemoteParticipant, RemoteTrackPublication, RemoteVideoTrack, TrackDimension, TrackSource,
};
use livekit::webrtc::video_stream::native::NativeVideoStream;
use owncord_voice_api::{PictureSize, VideoKind, VideoSource};

use super::identity_user;
use super::livekit::{Subscription, classify_subscription};
use crate::video::Frame;

/// Decoded frames of one remote track; only the newest waits.
pub(crate) type FrameStream = Pin<Box<dyn Stream<Item = Frame> + Send + 'static>>;

/// The sources to receive, each with the size it is drawn in; `None` when
/// it is not visible now.
pub(crate) type WantedVideo = HashMap<VideoSource, Option<PictureSize>>;

/// What a room reports about remote video.
pub(crate) enum VideoSignal {
    /// A source this client asked for arrives. It stays until its
    /// publication ends, paused while it is not wanted.
    Started {
        /// The track's id in the room.
        sid: Arc<str>,
        source: VideoSource,
        /// Its decoded frames; ends when the track does.
        frames: FrameStream,
    },
    /// A source this client asked for is not frame-encrypted with the call's
    /// scheme: not received (E2E-5).
    Refused(VideoSource),
    /// A track stopped arriving.
    Ended {
        /// The track's id.
        sid: Arc<str>,
    },
    /// A participant's source is no longer in the room.
    Gone(VideoSource),
}

impl fmt::Debug for VideoSignal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Started { sid, source, .. } => f
                .debug_struct("Started")
                .field("sid", sid)
                .field("source", source)
                .finish_non_exhaustive(),
            Self::Refused(source) => f.debug_tuple("Refused").field(source).finish(),
            Self::Ended { sid } => f.debug_struct("Ended").field("sid", sid).finish(),
            Self::Gone(source) => f.debug_tuple("Gone").field(source).finish(),
        }
    }
}

/// What to do with one publication.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Nothing to change now.
    Leave,
    /// Asked for, but not encrypted with the call's scheme.
    Refuse,
    Subscribe,
    /// Received: in this size, or paused.
    Draw(Option<PictureSize>),
}

fn step(
    wanted: Option<Option<PictureSize>>,
    encryption: EncryptionType,
    subscribed: bool,
    arrives: bool,
) -> Step {
    match wanted {
        // Paused, not unsubscribed: the SDK never reports a track again
        // that was unsubscribed once (G-643).
        None if arrives => Step::Draw(None),
        None => Step::Leave,
        Some(_) if encryption != EncryptionType::Gcm => Step::Refuse,
        Some(_) if !subscribed => Step::Subscribe,
        // The media server takes a size only for a track that arrives.
        Some(_) if !arrives => Step::Leave,
        Some(size) => Step::Draw(size),
    }
}

/// The source of a publication, when it is a picture of a user.
pub(super) fn source(
    participant: &RemoteParticipant,
    publication: &RemoteTrackPublication,
) -> Option<VideoSource> {
    let kind = match publication.source() {
        TrackSource::Camera => VideoKind::Camera,
        TrackSource::Screenshare => VideoKind::Screen,
        _ => return None,
    };
    let user = identity_user(participant.identity().as_str())?;
    Some(VideoSource { user, kind })
}

/// What this client wants to see. The engine changes it while the room's
/// event forwarder meets new publications, so both apply it under one lock:
/// the last to apply always applies the latest. Applying is synchronous.
#[derive(Default)]
pub(super) struct VideoReceiver(Mutex<WantedVideo>);

impl VideoReceiver {
    fn lock(&self) -> MutexGuard<'_, WantedVideo> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Receives exactly `wanted` from now on. The answer lists the sources
    /// that are refused.
    pub(super) fn want(&self, room: &Room, wanted: WantedVideo) -> Vec<VideoSource> {
        let mut current = self.lock();
        let old = std::mem::replace(&mut *current, wanted);
        let mut refused = Vec::new();
        for participant in room.remote_participants().into_values() {
            for publication in participant.track_publications().into_values() {
                let Some(source) = source(&participant, &publication) else {
                    continue;
                };
                let now = current.get(&source).copied();
                if now != old.get(&source).copied() && !apply(now, &publication) {
                    refused.push(source);
                }
            }
        }
        refused
    }

    /// Treats a publication that is new, or that now arrives, as wanted or
    /// not. The signal says it was refused.
    pub(super) fn meet(
        &self,
        source: VideoSource,
        publication: &RemoteTrackPublication,
    ) -> Option<VideoSignal> {
        let wanted = self.lock();
        (!apply(wanted.get(&source).copied(), publication)).then_some(VideoSignal::Refused(source))
    }

    /// A track that arrives: its frames, when they are really decrypted.
    /// Also when it is no longer wanted, as it may be again.
    pub(super) fn arrived(
        &self,
        source: VideoSource,
        publication: &RemoteTrackPublication,
        track: &RemoteVideoTrack,
        cryptor: bool,
    ) -> VideoSignal {
        if classify_subscription(publication.encryption_type(), cryptor) == Subscription::Refuse {
            // Never show media the publisher did not encrypt.
            publication.set_subscribed(false);
            return VideoSignal::Refused(source);
        }
        let wanted = self.lock();
        apply(wanted.get(&source).copied(), publication);
        VideoSignal::Started {
            sid: Arc::from(publication.sid().to_string()),
            source,
            frames: Box::pin(NativeVideoStream::new(track.rtc_track())),
        }
    }
}

/// Carries out the [`Step`] for one publication; `false` when it is refused.
fn apply(wanted: Option<Option<PictureSize>>, publication: &RemoteTrackPublication) -> bool {
    let step = step(
        wanted,
        publication.encryption_type(),
        publication.is_desired(),
        publication.is_subscribed(),
    );
    match step {
        Step::Leave => {}
        Step::Refuse => return false,
        Step::Subscribe => publication.set_subscribed(true),
        Step::Draw(size) => {
            let Some(track) = publication.track() else {
                return true;
            };
            // One message carries both: whether to send at all, read from
            // the track, and the size. The media server picks the smallest
            // copy that covers it. (`set_enabled` sends a message of its
            // own, which can overtake this one.)
            let size = if let Some(PictureSize { width, height }) = size {
                track.enable();
                TrackDimension(width, height)
            } else {
                track.disable();
                publication.dimension()
            };
            publication.update_video_dimensions(size);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_wanted_and_encrypted_source_is_received() {
        use EncryptionType::{Custom, Gcm, None as Clear};
        let size = Some(PictureSize {
            width: 320,
            height: 180,
        });
        for (wanted, encryption, subscribed, arrives, want) in [
            (None, Gcm, false, false, Step::Leave),
            (None, Gcm, true, true, Step::Draw(None)),
            (None, Gcm, true, false, Step::Leave),
            (None, Clear, false, false, Step::Leave),
            (Some(size), Clear, false, false, Step::Refuse),
            (Some(size), Custom, false, false, Step::Refuse),
            (Some(None), Clear, true, true, Step::Refuse),
            (Some(size), Gcm, false, false, Step::Subscribe),
            (Some(None), Gcm, false, false, Step::Subscribe),
            (Some(size), Gcm, true, false, Step::Leave),
            (Some(size), Gcm, true, true, Step::Draw(size)),
            (Some(None), Gcm, true, true, Step::Draw(None)),
        ] {
            assert_eq!(
                step(wanted, encryption, subscribed, arrives),
                want,
                "{wanted:?} {encryption:?} subscribed={subscribed} arrives={arrives}"
            );
        }
    }
}
