//! The media room of one join attempt, behind a small trait so the engine's
//! state handling runs in tests without a LiveKit server (section 12).

mod livekit;
mod newest;
mod ready_video;
mod receive_sound;
mod receive_video;
mod stats;
mod stereo;
mod stream_stats;
mod url;
mod video_track;

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use futures_util::Stream;
use owncord_crypto::KeySlot;
use owncord_proto::UserId;
use owncord_voice_api::{SharedSound, SoundSource, VideoSource, VoiceToken};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::audio::Sound;
use crate::video::Encoders;

pub(crate) use self::livekit::LiveKitConnector;
pub(crate) use self::receive_sound::WantedSounds;
pub(crate) use self::receive_video::{FrameStream, VideoSignal, WantedVideo};
#[cfg(test)]
pub(crate) use self::stats::Packets;
pub(crate) use self::stats::{RoomCounters, StatsMeter};
#[cfg(test)]
pub(crate) use self::stream_stats::Layer;
pub(crate) use self::stream_stats::{Allowed, Sending, SentCopy, StreamCounters, StreamMeter};
pub(crate) use self::url::signal_url;
pub(crate) use self::video_track::{Copies, Maker, VideoSpec};

/// A boxed future the engine can hold in its task set.
pub(crate) type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// Capacity of a room's event queue to the engine.
pub(crate) const ROOM_EVENT_CAPACITY: usize = 32;

/// Decoded audio of one remote track: 48 kHz in the channels of its
/// [`Sound`], about 10 ms per item.
pub(crate) type PcmStream = Pin<Box<dyn Stream<Item = Vec<i16>> + Send + 'static>>;

/// A remote microphone or shared sound this client now receives.
pub(crate) struct RemoteAudio {
    /// The track's id in the room.
    pub(crate) sid: Arc<str>,
    /// Its participant's user: nobody else is played.
    pub(crate) user: UserId,
    pub(crate) sound: Sound,
    /// Its decoded audio; ends when the track does.
    pub(crate) pcm: PcmStream,
}

impl fmt::Debug for RemoteAudio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteAudio")
            .field("sid", &self.sid)
            .field("user", &self.user)
            .field("sound", &self.sound)
            .finish_non_exhaustive()
    }
}

/// What a room reports: its media connection and remote audio tracks.
#[derive(Debug)]
pub(crate) enum RoomSignal {
    /// The SDK is restoring the media connection.
    Reconnecting,
    /// The SDK restored it.
    Reconnected,
    /// The connection ended, whoever ended it: the call may be joined again
    /// with a new room. A user who is out of the channel hears that from
    /// the OwnCord server.
    Lost,
    /// What the media server takes from this user changed.
    Rights(Rights),
    /// A publication of this client was withdrawn by the room: the SDK
    /// published it again after a reconnect and it was not encrypted.
    Withdrawn,
    /// A remote microphone or shared sound to play.
    RemoteAudio(RemoteAudio),
    /// A remote microphone track whose publication is not frame-encrypted
    /// with the call's scheme: not played, and unsubscribed (E2E-5).
    RemoteAudioRefused {
        /// Its participant's user, when the identity names one.
        user: Option<UserId>,
    },
    /// A remote track stopped arriving (unsubscribed, unpublished, its
    /// participant left).
    RemoteAudioEnded {
        /// The track's id.
        sid: Arc<str>,
    },
    /// Every sound others share in the room now, in order.
    SharedSounds(Vec<SoundSource>),
    /// Something about remote cameras and screens.
    Video(VideoSignal),
    /// Everyone the media server hears speak now (the whole set, this
    /// client's user included).
    Speakers(Vec<UserId>),
    /// The SDK's frame cryptor of a participant changed state.
    E2ee {
        /// The participant's user, when the identity names one.
        user: Option<UserId>,
        /// `false` for a failed state (decryption, encryption, key).
        ok: bool,
        /// The state's name.
        state: &'static str,
    },
}

/// The user id in a participant identity: `user-<id>`, optionally followed
/// by `:<join token>` (the server's `participantIdentity`).
pub(crate) fn identity_user(identity: &str) -> Option<UserId> {
    let rest = identity.strip_prefix("user-")?;
    let digits = rest.split_once(':').map_or(rest, |(d, _)| d);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    UserId::new(digits.parse().ok()?)
}

/// This client's published microphone track.
pub(crate) trait LocalMic: Send + Sync + 'static {
    /// Where captured frames go: the track's source.
    fn sink(&self) -> Arc<dyn crate::audio::FrameSink>;
    /// Mutes the track in place (the publication stays, no renegotiation).
    fn set_muted(&self, muted: bool);
    /// Whether the room still holds its publication. The SDK publishes the
    /// track again after a full reconnect, which can fail.
    fn is_published(&self) -> bool;
    /// Ends the publication, whether or not the media server did already.
    /// Bounded in time.
    fn withdraw(self: Box<Self>) -> BoxFuture<()>;
}

/// This client's published camera or screen.
pub(crate) trait LocalVideo: Send + Sync + 'static {
    /// Where the pictures go: the track's source.
    fn sink(&self) -> Arc<dyn crate::outlets::PictureSink>;
    /// Sends it as `spec` from now on, which fits what it was published with
    /// ([`VideoSpec::fits`]). Whether that worked.
    fn follow(&self, spec: &VideoSpec) -> bool;
    /// How it goes now; `None` when that could not be read. Bounded in time.
    fn counters(&self) -> BoxFuture<Option<StreamCounters>>;
    /// Whether the room still holds its publication (see
    /// [`LocalMic::is_published`]).
    fn is_published(&self) -> bool;
    /// Ends the publication, whether or not the media server did already.
    /// Bounded in time.
    fn withdraw(self: Box<Self>) -> BoxFuture<()>;
}

/// A sound this client shares, published.
pub(crate) trait LocalSound: Send + Sync + 'static {
    /// Where the sound goes: the track's source.
    fn sink(&self) -> Arc<dyn crate::app_sound::SoundSink>;
    /// Whether the room still holds its publication (see
    /// [`LocalMic::is_published`]).
    fn is_published(&self) -> bool;
    /// Ends the publication, whether or not the media server did already.
    /// Bounded in time.
    fn withdraw(self: Box<Self>) -> BoxFuture<()>;
}

/// What the media server takes from this user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rights {
    pub(crate) microphone: bool,
    pub(crate) camera: bool,
    pub(crate) screen: bool,
    /// The sound of a screen, and music.
    pub(crate) shared_sound: bool,
}

impl Rights {
    pub(crate) const ALL: Self = Self {
        microphone: true,
        camera: true,
        screen: true,
        shared_sound: true,
    };
}

/// The track was not published (no publish grant, a timeout, or the
/// media server did not take it encrypted: then it is withdrawn).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PublishFailed;

/// One frame key for one slot.
pub(crate) struct SlotKey {
    pub(crate) slot: KeySlot,
    pub(crate) material: Zeroizing<Vec<u8>>,
}

/// Everything a join needs. `keys` holds every key the call has (at least
/// one); `send` is the slot to send with.
pub(crate) struct RoomRequest {
    pub(crate) url: ::url::Url,
    pub(crate) token: VoiceToken,
    pub(crate) keys: Vec<SlotKey>,
    pub(crate) send: KeySlot,
    /// The call had a room before. The engine asks again by itself then, so
    /// this is one request: the server only takes so many in a minute.
    pub(crate) rejoin: bool,
}

/// A joined room and its events. The receiver ends when the room is gone.
pub(crate) struct Joined {
    pub(crate) room: Box<dyn MediaRoom>,
    pub(crate) events: mpsc::Receiver<RoomSignal>,
    /// What the media server takes from this user at the join; a change
    /// comes as [`RoomSignal::Rights`].
    pub(crate) rights: Rights,
}

/// A join that did not complete (the detail stays out: SDK errors can carry
/// the URL, whose query holds the access token).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JoinFailed;

/// Makes rooms. One per engine.
pub(crate) trait RoomConnector: Send + Sync + 'static {
    /// Whether the pinned signalling clients are the registered ones
    /// (`owncord_transport::livekit_clients_ready`). Checked before every
    /// join; a join is refused without them.
    fn clients_ready(&self) -> bool;

    /// By how much longer than `wait` this client waits before it joins
    /// again, so that all who lost a room together do not come back at once.
    fn spread(&self, wait: Duration) -> Duration;

    /// The video formats this client can show, for the call to announce.
    fn video_formats(&self) -> BoxFuture<Vec<Arc<str>>>;

    /// The video formats this client can send.
    fn encoders(&self) -> BoxFuture<Encoders>;

    /// Joins a room with E2EE on. The future is bounded in time and ends
    /// soon after `cancel` fires. A join that ends without returning its
    /// room waits a while for that room's close, which usually covers it
    /// (G-214); a shorter while when `stop` fired too (the engine is
    /// closing within the shutdown budget).
    fn connect(
        &self,
        request: RoomRequest,
        cancel: CancellationToken,
        stop: CancellationToken,
    ) -> BoxFuture<Result<Joined, JoinFailed>>;
}

/// A joined room. Key calls are synchronous and quick.
pub(crate) trait MediaRoom: Send + Sync + 'static {
    /// Puts `material` in `slot` of the key provider. `false` when the SDK
    /// refused it.
    fn set_key(&self, slot: KeySlot, material: &[u8]) -> bool;

    /// Sends with the key in `slot` from now on, also for tracks published
    /// later.
    fn send_with(&self, slot: KeySlot);

    /// Sends none of this client's media while `hold` is set, also of tracks
    /// published later. The publications stay.
    fn hold(&self, hold: bool);

    /// Publishes a microphone track, sent with `bitrate` bit/s when the
    /// server gave one. The future sets the send key slot on
    /// the track's new sender right after the publish returns and checks
    /// the track is encrypted, before it hands the track back: no frame is
    /// fed before that (E2E-5, G-057). Bounded in time.
    fn publish_microphone(
        &self,
        bitrate: Option<u32>,
    ) -> BoxFuture<Result<Box<dyn LocalMic>, PublishFailed>>;

    /// Publishes a video track, in the way of [`Self::publish_microphone`].
    fn publish_video(
        &self,
        spec: VideoSpec,
    ) -> BoxFuture<Result<Box<dyn LocalVideo>, PublishFailed>>;

    /// Publishes a shared sound in stereo, in the way of
    /// [`Self::publish_microphone`].
    fn publish_sound(
        &self,
        sound: SharedSound,
    ) -> BoxFuture<Result<Box<dyn LocalSound>, PublishFailed>>;

    /// Receives exactly these cameras and screens from now on, whether they
    /// are published already or later; what arrives comes as
    /// [`RoomSignal::Video`]. The answer lists those that are refused
    /// because they are not encrypted with the call's scheme.
    fn receive_video(&self, wanted: WantedVideo) -> Vec<VideoSource>;

    /// Has the media server add repair packets to every camera and screen
    /// this client receives, now or later, while packets get lost; a room
    /// starts without.
    fn repair_video(&self, on: bool);

    /// Receives exactly these shared sounds from now on, whether they are
    /// published already or later; what arrives comes as
    /// [`RoomSignal::RemoteAudio`] once and is paused while it is not
    /// wanted.
    fn receive_sounds(&self, wanted: WantedSounds);

    /// The room's traffic counters now; `None` when they could not be read.
    /// Bounded in time.
    fn counters(&self) -> BoxFuture<Option<RoomCounters>>;

    /// How a camera or screen goes that this client receives; `None` when
    /// that could not be read. Bounded in time.
    fn video_counters(&self, source: VideoSource) -> BoxFuture<Option<StreamCounters>>;

    /// Leaves the room and ends its tasks. Bounded in time. The room stays
    /// with its owner meanwhile, so a close that is dropped half-way can be
    /// started again.
    fn close(&self) -> BoxFuture<()>;
}

#[cfg(test)]
mod tests {
    use super::identity_user;

    #[test]
    fn a_participant_identity_names_its_user() {
        let id = |raw: i64| owncord_proto::UserId::new(raw);
        assert_eq!(identity_user("user-12"), id(12));
        assert_eq!(identity_user("user-12:join-token"), id(12));
        for bad in [
            "user-", "user-0", "user--1", "user-1x", "12", "bot-3", "user-+4",
        ] {
            assert_eq!(identity_user(bad), None, "{bad}");
        }
    }
}
