//! Remote cameras and screens of a LiveKit room: which ones are received,
//! in what size, and their decoded frames.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::future::ready;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::{Stream, StreamExt};
use livekit::e2ee::EncryptionType;
use livekit::options::FecProtection;
use livekit::prelude::{
    RemoteParticipant, RemoteTrack, RemoteTrackPublication, TrackDimension, TrackKind, TrackSource,
};
use livekit::webrtc::video_stream::native::NativeVideoStream;
use owncord_voice_api::{PictureSize, VideoKind, VideoSource};
use tokio::task::AbortHandle;

use super::livekit::{Subscription, classify_subscription};
use super::newest::{Candidate, Candidates, Turn};
use super::stream_stats::{self, StreamCounters};
use super::{BoxFuture, identity_user};
use crate::video::{Frame, fits};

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
        /// Its sender switched it off for now.
        muted: bool,
        /// Its decoded frames; ends when the track does.
        frames: FrameStream,
    },
    /// A track was switched off by its sender, or on again.
    Muted {
        /// The track's id.
        sid: Arc<str>,
        muted: bool,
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
            Self::Muted { sid, muted } => f
                .debug_struct("Muted")
                .field("sid", sid)
                .field("muted", muted)
                .finish(),
            Self::Refused(source) => f.debug_tuple("Refused").field(source).finish(),
            Self::Ended { sid } => f.debug_struct("Ended").field("sid", sid).finish(),
            Self::Gone(source) => f.debug_tuple("Gone").field(source).finish(),
        }
    }
}

/// What to do with one publication.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Nothing to change now.
    Leave,
    /// Asked for, but not encrypted with the call's scheme: not received,
    /// or no longer.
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
        // Paused, not unsubscribed: a track that was unsubscribed once may
        // not be reported again (G-643).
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
        _ if publication.kind() != TrackKind::Video => return None,
        TrackSource::Camera => VideoKind::Camera,
        TrackSource::Screenshare => VideoKind::Screen,
        _ => return None,
    };
    let user = identity_user(participant.identity().as_str())?;
    Some(VideoSource { user, kind })
}

/// How long after the last change the settings of every track are sent once
/// more (G-641).
const SETTLED_AFTER: Duration = Duration::from_millis(300);

/// What this client wants to see. The engine changes it while the room's
/// event forwarder meets new publications, so both apply it under one lock:
/// the last to apply always applies the latest. Applying is synchronous.
#[derive(Default)]
pub(super) struct VideoReceiver(Arc<Mutex<Receiving>>);

#[derive(Default)]
struct Receiving {
    wanted: WantedVideo,
    /// A sender with more than one publication of a source (it changes its
    /// video format) is received once.
    published: HashMap<VideoSource, Candidates<RemoteTrackPublication>>,
    /// Sources that sent a frame too large to draw: nothing more is received
    /// of them in this room.
    too_large: HashSet<VideoSource>,
    /// Whether lost packets are repaired; `None` until that is first asked
    /// for.
    repair: Option<bool>,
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
    fn wants(&self, source: VideoSource) -> Option<Option<PictureSize>> {
        let size = self.wanted.get(&source).copied();
        size.filter(|_| !self.too_large.contains(&source))
    }
}

impl VideoReceiver {
    fn lock(&self) -> MutexGuard<'_, Receiving> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Receives exactly `wanted` from now on. The answer lists the sources
    /// that are refused.
    pub(super) fn want(&self, wanted: WantedVideo) -> Vec<VideoSource> {
        let mut receiving = self.lock();
        let old = std::mem::replace(&mut receiving.wanted, wanted);
        let mut refused = Vec::new();
        let mut drawn = false;
        for (source, candidates) in &receiving.published {
            let now = receiving.wants(*source);
            let Some(newest) = candidates.newest() else {
                continue;
            };
            if now == old.get(source).copied() {
                continue;
            }
            match apply(now, &newest.publication) {
                Step::Refuse => refused.push(*source),
                Step::Draw(_) => drawn = true,
                Step::Leave | Step::Subscribe => {}
            }
        }
        if drawn {
            self.settle(&mut receiving);
        }
        refused
    }

    /// Has the media server repair what gets lost, or no longer, in every
    /// video now and later.
    pub(super) fn repair(&self, on: bool) {
        let mut receiving = self.lock();
        if receiving.repair.unwrap_or(false) == on {
            return;
        }
        receiving.repair = Some(on);
        for publication in receiving.published.values().flat_map(Candidates::iter) {
            publication.set_fec_protection(protection(on));
        }
        self.settle(&mut receiving);
    }

    /// How `source` arrives now.
    pub(super) fn counters(&self, source: VideoSource) -> BoxFuture<Option<StreamCounters>> {
        let track = (self.lock().published.get(&source))
            .and_then(Candidates::newest)
            .and_then(|newest| newest.publication.track());
        Box::pin(async move {
            match track {
                Some(RemoteTrack::Video(track)) => stream_stats::counters(track.get_stats()).await,
                _ => None,
            }
        })
    }

    /// Treats a new publication as wanted or not. The signal says it was
    /// refused, or that the older one no longer shows.
    pub(super) fn meet(
        &self,
        source: VideoSource,
        participant: &RemoteParticipant,
        publication: &RemoteTrackPublication,
    ) -> Option<VideoSignal> {
        let mut receiving = self.lock();
        if let Some(on) = receiving.repair {
            // Kept by the SDK, and sent when the track arrives.
            publication.set_fec_protection(protection(on));
        }
        let turn = receiving
            .published
            .entry(source)
            .or_default()
            .meet(Candidate {
                sid: publication.sid().to_string(),
                joined_at: participant.joined_at(),
                encrypted: publication.encryption_type() == EncryptionType::Gcm,
                arrived: false,
                publication: publication.clone(),
            });
        let ended = turn.old.as_ref().filter(|old| old.arrived);
        let ended = ended.map(|old| VideoSignal::Ended {
            sid: Arc::from(old.sid.as_str()),
        });
        self.hand_over(&mut receiving, source, turn).or(ended)
    }

    /// A publication ended. The signal says that the source did, or shows
    /// the older one instead.
    pub(super) fn gone(
        &self,
        source: VideoSource,
        publication: &RemoteTrackPublication,
    ) -> Option<VideoSignal> {
        let mut receiving = self.lock();
        let candidates = receiving.published.get_mut(&source)?;
        let turn = candidates.gone(publication.sid().as_str());
        if candidates.is_empty() {
            receiving.published.remove(&source);
            return Some(VideoSignal::Gone(source));
        }
        self.hand_over(&mut receiving, source, turn)
    }

    /// A track that arrives: its frames, when they are really decrypted.
    /// Also when it is no longer wanted, as it may be again. One that a newer
    /// one replaced meanwhile is paused.
    pub(super) fn arrived(
        &self,
        source: VideoSource,
        publication: &RemoteTrackPublication,
        cryptor: bool,
    ) -> Option<VideoSignal> {
        let mut receiving = self.lock();
        let sid = publication.sid();
        if classify_subscription(publication.encryption_type(), cryptor) == Subscription::Refuse {
            // Never show media the publisher did not encrypt.
            give_up(publication);
            let candidates = receiving.published.get_mut(&source)?;
            let newest = candidates.is_newest(sid.as_str());
            let turn = candidates.refuse(sid.as_str());
            if turn.new.is_none() {
                return newest.then_some(VideoSignal::Refused(source));
            }
            return self.hand_over(&mut receiving, source, turn);
        }
        let candidates = receiving.published.get_mut(&source)?;
        candidates.arrived(sid.as_str());
        let newest = candidates.is_newest(sid.as_str());
        let wanted = if newest {
            receiving.wants(source)
        } else {
            None
        };
        if let Step::Draw(_) = apply(wanted, publication) {
            self.settle(&mut receiving);
        }
        newest.then(|| self.start(source, publication)).flatten()
    }

    /// Has another publication of `source` received than before. The signal
    /// shows it, when its track is here already, or says it is refused.
    fn hand_over(
        &self,
        receiving: &mut Receiving,
        source: VideoSource,
        turn: Turn<RemoteTrackPublication>,
    ) -> Option<VideoSignal> {
        // Paused, not unsubscribed: it may be the newest again (G-643).
        let mut drawn = turn
            .old
            .is_some_and(|old| matches!(apply(None, &old.publication), Step::Draw(_)));
        let signal = turn.new.and_then(|new| {
            let step = apply(receiving.wants(source), &new.publication);
            drawn |= matches!(step, Step::Draw(_));
            if step == Step::Refuse {
                return Some(VideoSignal::Refused(source));
            }
            let shown = new.arrived && !receiving.too_large.contains(&source);
            shown.then(|| self.start(source, &new.publication))?
        });
        if drawn {
            self.settle(receiving);
        }
        signal
    }

    /// The frames of a track that is here.
    fn start(
        &self,
        source: VideoSource,
        publication: &RemoteTrackPublication,
    ) -> Option<VideoSignal> {
        let Some(RemoteTrack::Video(track)) = publication.track() else {
            return None;
        };
        Some(VideoSignal::Started {
            sid: Arc::from(publication.sid().to_string()),
            source,
            muted: publication.is_muted(),
            frames: Box::pin(until_too_large(
                NativeVideoStream::new(track.rtc_track()),
                self.refuse(source, publication),
            )),
        })
    }

    /// Stops receiving `source` for good, when called.
    fn refuse(
        &self,
        source: VideoSource,
        publication: &RemoteTrackPublication,
    ) -> impl FnOnce() + Send + 'static {
        let state = Arc::downgrade(&self.0);
        let publication = publication.clone();
        move || {
            tracing::warn!(target: "owncord_voice", "a remote video is too large: no longer received");
            if let Some(state) = state.upgrade() {
                let mut receiving = state.lock().unwrap_or_else(PoisonError::into_inner);
                receiving.too_large.insert(source);
            }
            give_up(&publication);
        }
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
                match receiving.repair {
                    // This message has the size in it, too.
                    Some(on) => publication.set_fec_protection(protection(on)),
                    None => publication.update_video_dimensions(publication.dimension()),
                }
            }
        });
        if let Some(old) = receiving.settle.replace(settle.abort_handle()) {
            old.abort();
        }
    }
}

/// After J3vb/OwnCord (AGPL-3.0) `Client/src/features/voice/videoFec.ts`: the
/// adaptive mode adds packets only while the receiver reports loss.
fn protection(repair: bool) -> FecProtection {
    if repair {
        FecProtection::adaptive()
    } else {
        FecProtection::DISABLED
    }
}

/// `frames` up to the first that is too large to draw; `refuse` runs then.
fn until_too_large(
    frames: impl Stream<Item = Frame> + Send + 'static,
    refuse: impl FnOnce() + Send + 'static,
) -> impl Stream<Item = Frame> + Send + 'static {
    let mut refuse = Some(refuse);
    frames.take_while(move |frame| {
        let fits = fits(frame);
        if !fits && let Some(refuse) = refuse.take() {
            refuse();
        }
        ready(fits)
    })
}

/// Stops receiving a publication for good (G-643).
fn give_up(publication: &RemoteTrackPublication) {
    if let Some(track) = publication.track() {
        track.disable();
    }
    publication.set_subscribed(false);
}

/// Carries out the [`Step`] for one publication, and says which it was.
fn apply(wanted: Option<Option<PictureSize>>, publication: &RemoteTrackPublication) -> Step {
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
        Step::Draw(size) => {
            let Some(track) = publication.track() else {
                return Step::Leave;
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
    step
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use livekit::webrtc::prelude::{I420Buffer, VideoFrame, VideoRotation};
    use owncord_proto::UserId;

    use super::*;

    fn frame(width: u32, height: u32) -> Frame {
        let buffer = I420Buffer::new(width, height);
        VideoFrame {
            rotation: VideoRotation::VideoRotation0,
            timestamp_us: 0,
            frame_metadata: None,
            buffer: Box::new(buffer),
        }
    }

    #[tokio::test]
    async fn the_first_frame_that_is_too_large_ends_a_track() {
        let refused = Arc::new(AtomicU32::new(0));
        let count = refused.clone();
        let frames = [frame(64, 48), frame(9_000, 9_000), frame(64, 48)];
        let drawn = until_too_large(futures_util::stream::iter(frames), move || {
            count.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(drawn.count().await, 1);
        assert_eq!(refused.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_source_that_was_too_large_is_not_asked_for_again() {
        let source = VideoSource {
            user: UserId::new(5).unwrap(),
            kind: VideoKind::Screen,
        };
        let mut receiving = Receiving::default();
        receiving.wanted.insert(source, None);
        assert_eq!(receiving.wants(source), Some(None));
        receiving.too_large.insert(source);
        assert_eq!(receiving.wants(source), None);
    }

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
