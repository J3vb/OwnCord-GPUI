//! The LiveKit room (livekit =0.13.0, D-07). Room options and the key
//! provider follow the interop probe and the current client's native session
//! (J3vb/OwnCord `Client/src-tauri/src/native_voice/session.rs`, AGPL-3.0).

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::{FutureExt, StreamExt};
use livekit::e2ee::key_provider::{KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::options::audio::MUSIC_HIGH_QUALITY_STEREO;
use livekit::options::{AudioEncoding, TrackPublishOptions};
use livekit::prelude::{
    LocalAudioTrack, LocalTrack, Participant, RemoteParticipant, RemoteTrack,
    RemoteTrackPublication, Room, RoomEvent, RoomOptions, TrackKind, TrackPublication, TrackSid,
    TrackSource,
};
use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_source::{AudioSourceOptions, RtcAudioSource};
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::webrtc::native::frame_cryptor::EncryptionState;
use owncord_crypto::KeySlot;
use owncord_proto::UserId;
use owncord_voice_api::{SharedSound, VideoSource};
use secrecy::ExposeSecret;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::{
    BoxFuture, JoinFailed, Joined, LocalMic, LocalSound, LocalVideo, MediaRoom, PublishFailed,
    ROOM_EVENT_CAPACITY, RemoteAudio, Rights, RoomConnector, RoomCounters, RoomRequest, RoomSignal,
    VideoSignal, VideoSpec, WantedSounds, WantedVideo, identity_user,
    publish::LiveKitVideo,
    sound::{self, SoundReceiver},
    stats, stereo,
    video::{self, VideoReceiver},
};
use crate::app_sound::{Block, SoundSink};
use crate::audio::{FRAME, FrameSink, SAMPLE_RATE, Sound};
use crate::video::Encoders;

/// The longest a join may take, signalling retries included.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// The longest leaving a room may take.
pub(crate) const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// The longest publishing a track may take.
pub(crate) const PUBLISH_TIMEOUT: Duration = Duration::from_secs(10);

/// The longest reading the room's counters may take.
pub(crate) const COUNTERS_TIMEOUT: Duration = Duration::from_secs(2);

/// Joins LiveKit rooms through the pinned signalling clients.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct LiveKitConnector;

impl RoomConnector for LiveKitConnector {
    fn clients_ready(&self) -> bool {
        owncord_transport::livekit_clients_ready()
    }

    fn video_formats(&self) -> BoxFuture<Vec<Arc<str>>> {
        Box::pin(crate::video::decodable())
    }

    fn encoders(&self) -> BoxFuture<Encoders> {
        Box::pin(crate::video::encoders())
    }

    fn connect(
        &self,
        request: RoomRequest,
        cancel: CancellationToken,
        stop: CancellationToken,
    ) -> BoxFuture<Result<Joined, JoinFailed>> {
        Box::pin(give_up_join(join(request), cancel, stop))
    }
}

/// How long a given-up join waits for the SDK's own close of the room it
/// may have made (G-214): long enough that it usually covers the close, or
/// briefly when the engine is stopping, to stay in the shutdown budget.
pub(crate) const GIVE_UP_WAIT: Duration = CLOSE_TIMEOUT;
/// The wait when the engine is stopping.
pub(crate) const GIVE_UP_WAIT_STOPPING: Duration = Duration::from_millis(250);

/// Runs `join` until it returns, `cancel` fires or [`CONNECT_TIMEOUT`]
/// passes. Given up, the join future is dropped: the SDK then closes a room
/// it made in a task of its own that cannot be joined from here, and has no
/// time bound of its own; this waits [`GIVE_UP_WAIT`] (which usually covers
/// it), or [`GIVE_UP_WAIT_STOPPING`] once `stop` fired, before it returns.
pub(crate) async fn give_up_join<F>(
    join: F,
    cancel: CancellationToken,
    stop: CancellationToken,
) -> Result<Joined, JoinFailed>
where
    F: Future<Output = Result<Joined, JoinFailed>>,
{
    tokio::select! {
        joined = join => return joined,
        () = cancel.cancelled() => {}
        () = tokio::time::sleep(CONNECT_TIMEOUT) => {}
    }
    let wait = if stop.is_cancelled() {
        GIVE_UP_WAIT_STOPPING
    } else {
        GIVE_UP_WAIT
    };
    tokio::time::sleep(wait).await;
    Err(JoinFailed)
}

/// livekit-client's external key provider: shared key, no ratchet, no
/// failure tolerance, default salt and PBKDF2 (section 9.4).
fn key_options() -> KeyProviderOptions {
    KeyProviderOptions {
        ratchet_window_size: 0,
        failure_tolerance: -1,
        ..KeyProviderOptions::default()
    }
}

/// The key ring index of `slot`, only when the provider's ring holds it:
/// the SDK aborts on an index outside its ring (G-021).
fn ring_index(provider: &KeyProvider, slot: KeySlot) -> Option<i32> {
    let index = i32::from(slot.index());
    (index <= 1 && index < provider.key_ring_size()).then_some(index)
}

fn set_key(provider: &KeyProvider, slot: KeySlot, material: &[u8]) -> bool {
    ring_index(provider, slot).is_some_and(|i| provider.set_shared_key(material.to_vec(), i))
}

/// The call's send slot. Storing it and putting it on this participant's
/// cryptors happen under one lock, so of the engine (a new slot), the
/// event forwarder (a track published) and a publish (its new sender), the
/// last to apply always applies the latest slot. The lock is never held
/// across an `.await`: applying is synchronous.
struct SendSlot(Mutex<KeySlot>);

impl SendSlot {
    fn new(slot: KeySlot) -> Self {
        Self(Mutex::new(slot))
    }

    /// Stores `new` (when given) and applies the current slot with `apply`,
    /// all under the lock.
    fn apply(&self, new: Option<KeySlot>, apply: impl FnOnce(KeySlot)) {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(new) = new {
            *slot = new;
        }
        apply(*slot);
    }
}

/// livekit 0.13 has no sender key index (G-057): set it on this
/// participant's own cryptors.
fn use_slot(room: &Room, provider: &KeyProvider, slot: KeySlot) {
    let Some(index) = ring_index(provider, slot) else {
        return;
    };
    let me = room.local_participant().identity();
    for ((identity, _), cryptor) in room.e2ee_manager().frame_cryptors() {
        if identity == me {
            cryptor.set_key_index(index);
        }
    }
}

/// What a room receives beside the microphones.
#[derive(Default)]
struct Receivers {
    video: VideoReceiver,
    sounds: SoundReceiver,
}

async fn join(request: RoomRequest) -> Result<Joined, JoinFailed> {
    let (room, events, rights) = open(request).await?;
    Ok(Joined {
        room: Box::new(room),
        events,
        rights,
    })
}

async fn open(
    request: RoomRequest,
) -> Result<(LiveKitRoom, mpsc::Receiver<RoomSignal>, Rights), JoinFailed> {
    let RoomRequest {
        url,
        token,
        mut keys,
        send,
    } = request;
    // `with_shared_key` fills slot 0, so slot 0's key goes first.
    keys.sort_by_key(|k| k.slot.index());
    let (first, rest) = keys.split_first().ok_or(JoinFailed)?;
    let provider = KeyProvider::with_shared_key(key_options(), first.material.to_vec());
    if first.slot != KeySlot::Zero && !set_key(&provider, first.slot, &first.material) {
        return Err(JoinFailed);
    }
    for k in rest {
        if !set_key(&provider, k.slot, &k.material) {
            return Err(JoinFailed);
        }
    }
    drop(keys);

    let mut options = RoomOptions::default();
    options.single_peer_connection = false;
    // Only what this client plays is received (see `subscribe`).
    options.auto_subscribe = false;
    // Copies of the camera that nobody draws are not encoded.
    options.dynacast = true;
    // Frame E2EE only: `encryption` would also encrypt data channels, which
    // livekit-client's e2ee path does not speak (G-058).
    #[expect(deprecated, reason = "G-058: frame-only E2EE needs the `e2ee` field")]
    {
        options.e2ee = Some(E2eeOptions {
            encryption_type: EncryptionType::Gcm,
            key_provider: provider.clone(),
        });
    }
    let (room, events) = Room::connect(url.as_str(), token.0.expose_secret(), options)
        .await
        .map_err(|_| JoinFailed)?;
    room.e2ee_manager().set_enabled(true);
    let room = Arc::new(room);
    let send = Arc::new(SendSlot::new(send));
    send.apply(None, |slot| use_slot(&room, &provider, slot));
    let checked = Checked::default();
    let receivers = Arc::new(Receivers::default());
    // Read before the events: a change since then is one of them.
    let rights = room
        .local_participant()
        .permission()
        .map_or(Rights::ALL, |p| {
            rights(p.can_publish, &p.can_publish_sources)
        });
    let (tx, rx) = mpsc::channel(ROOM_EVENT_CAPACITY);
    let forward = tokio::spawn(forward(
        events,
        tx,
        room.clone(),
        provider.clone(),
        send.clone(),
        checked.clone(),
        receivers.clone(),
    ));
    let room = LiveKitRoom {
        room,
        provider,
        send,
        checked,
        receivers,
        forward: Mutex::new(Some(forward)),
    };
    Ok((room, rx, rights))
}

/// The publications of this client that may take captured media: those known
/// to encrypt with the call's send slot (E2E-5). The SDK publishes a track
/// again after a full reconnect, under a new id, so nothing reaches that new
/// sender before it was checked too.
#[derive(Clone, Default)]
pub(super) struct Checked(Arc<Mutex<Publications>>);

#[derive(Default)]
struct Publications {
    checked: HashSet<TrackSid>,
    /// Those their owner ended. One ended while the SDK was publishing its
    /// track again comes back under a new id, and ends once it has.
    withdrawn: HashSet<TrackSid>,
}

impl Checked {
    fn all(&self) -> MutexGuard<'_, Publications> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, publication: TrackSid) {
        self.all().checked.insert(publication);
    }

    fn remove(&self, publication: &TrackSid) {
        self.all().checked.remove(publication);
    }

    pub(super) fn contains(&self, publication: &TrackSid) -> bool {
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
    fn ended_meanwhile(&self, before: &TrackSid, now: &TrackSid) -> bool {
        let withdrawn = &self.all().withdrawn;
        withdrawn.contains(before) || withdrawn.contains(now)
    }
}

/// `CAMERA`, `MICROPHONE`, `SCREEN_SHARE` and `SCREEN_SHARE_AUDIO` of LiveKit's `TrackSource`
/// (`livekit_models.proto`).
const CAMERA_SOURCE: i32 = 1;
const MICROPHONE_SOURCE: i32 = 2;
const SCREEN_SOURCE: i32 = 3;
const SCREEN_SOUND_SOURCE: i32 = 4;

/// What a participant with this permission may publish: an empty source list
/// means every source (LiveKit's rule).
fn rights(can_publish: bool, sources: &[i32]) -> Rights {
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
fn subscribe(
    participant: &RemoteParticipant,
    publication: &RemoteTrackPublication,
    receivers: &Receivers,
) -> Option<RoomSignal> {
    let Receivers { video, sounds } = receivers;
    if let Some(source) = sound::source(participant, publication) {
        return Some(RoomSignal::SharedSounds(sounds.meet(source, publication)));
    }
    if let Some(source) = video::source(participant, publication) {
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
fn ask_again(room: &Room) {
    for participant in room.remote_participants().into_values() {
        for publication in participant.track_publications().into_values() {
            if publication.is_desired() && !publication.is_subscribed() {
                publication.set_subscribed(true);
            }
        }
    }
}

/// Ends a publication for its owner; nothing captured reaches it any more.
pub(super) async fn withdraw(room: &Room, checked: &Checked, publication: TrackSid) {
    checked.withdraw(publication.clone());
    unpublish(room, &publication).await;
}

/// Ends a publication of this client, bounded in time.
async fn unpublish(room: &Room, publication: &TrackSid) {
    let participant = room.local_participant();
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, participant.unpublish_track(publication)).await;
}

/// Publishes `track` and hands it back once its sender uses the call's send
/// slot and the media server took it encrypted.
async fn publish(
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

/// Hands the room's connection events and remote tracks to the engine, asks for the tracks this client plays, and keeps the send slot
/// on tracks published later.
async fn forward(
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
                if let Some(source) = sound::source(&participant, &publication) {
                    match sounds.gone(source, &publication) {
                        Some(left) => RoomSignal::SharedSounds(left),
                        None => continue,
                    }
                } else {
                    let source = video::source(&participant, &publication);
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
                let shared = sound::source(&participant, &publication);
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
                let Some(source) = video::source(&participant, &publication) else {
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
fn muted(publication: &RemoteTrackPublication, muted: bool) -> RoomSignal {
    RoomSignal::Video(VideoSignal::Muted {
        sid: Arc::from(publication.sid().to_string()),
        muted,
    })
}

/// The identity of every participant whose speaking flag is set.
fn speaking(room: &Room) -> Vec<String> {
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
struct SpeakingFlags {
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

/// What to do with a subscribed remote track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Subscription {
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
pub(super) fn classify_subscription(encryption: EncryptionType, cryptor: bool) -> Subscription {
    if encryption == EncryptionType::Gcm && cryptor {
        Subscription::Play
    } else {
        Subscription::Refuse
    }
}

/// A frame cryptor state as (healthy, name). Anything that says frames did
/// not decrypt or encrypt, or a key is missing, is not healthy.
fn e2ee_state(state: EncryptionState) -> (bool, &'static str) {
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

/// The sample rate as libwebrtc's stream takes it.
#[expect(clippy::cast_possible_wrap, reason = "48 000 fits i32")]
const SAMPLE_RATE_I32: i32 = SAMPLE_RATE as i32;

/// The bit rate a microphone is sent with, inside what Opus takes.
fn mic_encoding(bitrate: u32) -> AudioEncoding {
    AudioEncoding {
        max_bitrate: u64::from(bitrate.clamp(6_000, 510_000)),
    }
}

struct LiveKitRoom {
    room: Arc<Room>,
    provider: KeyProvider,
    send: Arc<SendSlot>,
    checked: Checked,
    receivers: Arc<Receivers>,
    forward: Mutex<Option<JoinHandle<()>>>,
}

impl LiveKitRoom {
    fn take_forward(&self) -> Option<JoinHandle<()>> {
        self.forward
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

impl MediaRoom for LiveKitRoom {
    fn set_key(&self, slot: KeySlot, material: &[u8]) -> bool {
        set_key(&self.provider, slot, material)
    }

    fn send_with(&self, slot: KeySlot) {
        self.send.apply(Some(slot), |slot| {
            use_slot(&self.room, &self.provider, slot)
        });
    }

    fn publish_microphone(
        &self,
        bitrate: Option<u32>,
    ) -> BoxFuture<Result<Box<dyn LocalMic>, PublishFailed>> {
        let (room, provider, send) = (self.room.clone(), self.provider.clone(), self.send.clone());
        let checked = self.checked.clone();
        Box::pin(async move {
            // Unbuffered (queue 0): the sender hands over whole 10 ms frames
            // and `capture_frame` completes at once.
            let source = NativeAudioSource::new(AudioSourceOptions::default(), SAMPLE_RATE, 1, 0);
            let track = LocalAudioTrack::create_audio_track(
                "microphone",
                RtcAudioSource::Native(source.clone()),
            );
            let options = TrackPublishOptions {
                source: TrackSource::Microphone,
                // Without one: the SDK's own (48 kbit/s).
                audio_encoding: bitrate.map(mic_encoding),
                ..TrackPublishOptions::default()
            };
            let audio = LocalTrack::Audio(track.clone());
            publish(&room, &provider, &send, &checked, audio, options).await?;
            Ok(Box::new(LiveKitMic {
                room,
                track: track.clone(),
                sink: Arc::new(SourceSink {
                    track,
                    source,
                    checked,
                }),
            }) as Box<dyn LocalMic>)
        })
    }

    fn publish_video(
        &self,
        spec: VideoSpec,
    ) -> BoxFuture<Result<Box<dyn LocalVideo>, PublishFailed>> {
        let (room, provider, send) = (self.room.clone(), self.provider.clone(), self.send.clone());
        let checked = self.checked.clone();
        Box::pin(async move {
            let (track, source) = spec.track();
            let video = LocalTrack::Video(track.clone());
            publish(&room, &provider, &send, &checked, video, spec.options()).await?;
            let video = LiveKitVideo::new(room, track, source, checked);
            Ok(Box::new(video) as Box<dyn LocalVideo>)
        })
    }

    fn publish_sound(
        &self,
        sound: SharedSound,
    ) -> BoxFuture<Result<Box<dyn LocalSound>, PublishFailed>> {
        let (room, provider, send) = (self.room.clone(), self.provider.clone(), self.send.clone());
        let checked = self.checked.clone();
        Box::pin(async move {
            // Unbuffered, as the microphone: the capture paces it.
            let source = NativeAudioSource::new(AudioSourceOptions::default(), SAMPLE_RATE, 2, 0);
            let track = LocalAudioTrack::create_audio_track(
                sound::track_name(sound),
                RtcAudioSource::Native(source.clone()),
            );
            let audio = LocalTrack::Audio(track.clone());
            publish(&room, &provider, &send, &checked, audio, sound_options()).await?;
            stereo::watch(room.local_participant(), track.sid());
            Ok(Box::new(LiveKitSound {
                room,
                sink: Arc::new(SourceSink {
                    track,
                    source,
                    checked,
                }),
            }) as Box<dyn LocalSound>)
        })
    }

    fn receive_video(&self, wanted: WantedVideo) -> Vec<VideoSource> {
        self.receivers.video.want(wanted)
    }

    fn receive_sounds(&self, wanted: WantedSounds) {
        self.receivers.sounds.want(wanted);
    }

    fn counters(&self) -> BoxFuture<Option<RoomCounters>> {
        let room = self.room.clone();
        Box::pin(async move {
            let reports = tokio::time::timeout(COUNTERS_TIMEOUT, room.get_stats())
                .await
                .ok()?
                .ok()?;
            let mut all = reports.publisher_stats;
            all.extend(reports.subscriber_stats);
            Some(stats::read(&all))
        })
    }

    fn close(&self) -> BoxFuture<()> {
        let forward = self.take_forward();
        let room = self.room.clone();
        Box::pin(async move {
            if let Some(forward) = forward {
                forward.abort();
                let _ = forward.await;
            }
            let _ = tokio::time::timeout(CLOSE_TIMEOUT, room.close()).await;
        })
    }
}

/// The published microphone: its track and its source.
struct LiveKitMic {
    room: Arc<Room>,
    track: LocalAudioTrack,
    sink: Arc<SourceSink>,
}

impl LocalMic for LiveKitMic {
    fn sink(&self) -> Arc<dyn FrameSink> {
        self.sink.clone()
    }

    fn set_muted(&self, muted: bool) {
        if muted {
            self.track.mute();
        } else {
            self.track.unmute();
        }
    }

    fn is_published(&self) -> bool {
        self.room
            .local_participant()
            .track_publications()
            .contains_key(&self.track.sid())
    }

    fn withdraw(self: Box<Self>) -> BoxFuture<()> {
        Box::pin(async move {
            withdraw(&self.room, &self.sink.checked, self.track.sid()).await;
        })
    }
}

/// How music and a screen's sound are sent, as the current client does.
fn sound_options() -> TrackPublishOptions {
    TrackPublishOptions {
        source: TrackSource::ScreenshareAudio,
        dtx: false,
        red: false,
        audio_encoding: Some(MUSIC_HIGH_QUALITY_STEREO.encoding),
        stereo: true,
        ..TrackPublishOptions::default()
    }
}

/// A published shared sound.
struct LiveKitSound {
    room: Arc<Room>,
    sink: Arc<SourceSink>,
}

impl LocalSound for LiveKitSound {
    fn sink(&self) -> Arc<dyn SoundSink> {
        self.sink.clone()
    }

    fn is_published(&self) -> bool {
        self.room
            .local_participant()
            .track_publications()
            .contains_key(&self.sink.track.sid())
    }

    fn withdraw(self: Box<Self>) -> BoxFuture<()> {
        Box::pin(async move {
            let SourceSink { track, checked, .. } = &*self.sink;
            withdraw(&self.room, checked, track.sid()).await;
        })
    }
}

/// Feeds an audio track's source while its publication is a checked one.
struct SourceSink {
    track: LocalAudioTrack,
    source: NativeAudioSource,
    checked: Checked,
}

impl FrameSink for SourceSink {
    fn capture(&self, frame: &[i16; FRAME]) {
        self.feed(frame, 1);
    }
}

impl SoundSink for SourceSink {
    fn sound(&self, block: &Block) {
        self.feed(block, 2);
    }
}

impl SourceSink {
    /// Sends 10 ms with `channels` samples a frame.
    fn feed(&self, samples: &[i16], channels: u32) {
        if !self.checked.contains(&self.track.sid()) {
            return;
        }
        let frame = AudioFrame {
            data: samples.into(),
            sample_rate: SAMPLE_RATE,
            num_channels: channels,
            samples_per_channel: SAMPLES_PER_FRAME,
        };
        // Unbuffered source: the future is ready on its first poll.
        if let Some(Err(e)) = self.source.capture_frame(&frame).now_or_never() {
            tracing::debug!(target: "owncord_voice", error = %e.message, "frame not captured");
        }
    }
}

#[expect(clippy::cast_possible_truncation, reason = "480 fits u32")]
const SAMPLES_PER_FRAME: u32 = FRAME as u32;

impl Drop for LiveKitRoom {
    fn drop(&mut self) {
        if let Some(forward) = self.take_forward() {
            forward.abort();
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod real_server_tests;

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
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

    async fn given_up_after(stopping: bool) -> Duration {
        let (cancel, stop) = (CancellationToken::new(), CancellationToken::new());
        cancel.cancel();
        if stopping {
            stop.cancel();
        }
        let start = tokio::time::Instant::now();
        let result = give_up_join(std::future::pending(), cancel, stop).await;
        assert!(result.is_err());
        start.elapsed()
    }

    #[tokio::test(start_paused = true)]
    async fn a_given_up_join_waits_briefly_when_the_engine_stops() {
        assert_eq!(given_up_after(false).await, GIVE_UP_WAIT);
        assert_eq!(given_up_after(true).await, GIVE_UP_WAIT_STOPPING);
    }

    /// Two writers race on the send slot: the forwarder re-applies the
    /// current slot while the engine sets a new one. The engine's write
    /// waits for the forwarder's apply, so the new slot is applied last.
    #[test]
    fn the_send_slot_applied_last_is_the_latest() {
        use std::sync::mpsc::sync_channel;
        let slot = Arc::new(SendSlot::new(KeySlot::Zero));
        let applied = Arc::new(Mutex::new(Vec::new()));
        let (done_tx, done_rx) = sync_channel::<()>(1);
        slot.apply(None, |current| {
            // Mid-apply, the engine sets slot 1 on another thread.
            let engine = std::thread::spawn({
                let (slot, applied) = (slot.clone(), applied.clone());
                move || {
                    slot.apply(Some(KeySlot::One), |s| applied.lock().unwrap().push(s));
                    let _ = done_tx.send(());
                }
            });
            // Without the lock the engine would apply first, and this
            // stale apply would land after it.
            assert!(
                done_rx.recv_timeout(Duration::from_millis(100)).is_err(),
                "the engine's write waits for this apply"
            );
            applied.lock().unwrap().push(current);
            drop(engine);
        });
        done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(*applied.lock().unwrap(), [KeySlot::Zero, KeySlot::One]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_hung_join_is_given_up_at_the_connect_bound() {
        let start = tokio::time::Instant::now();
        let result = give_up_join(
            std::future::pending(),
            CancellationToken::new(),
            CancellationToken::new(),
        )
        .await;
        assert!(result.is_err());
        assert_eq!(start.elapsed(), CONNECT_TIMEOUT + GIVE_UP_WAIT);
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

    #[test]
    fn the_microphone_s_bit_rate_stays_in_what_opus_takes() {
        for (asked, sent) in [(0, 6_000), (64_000, 64_000), (900_000, 510_000)] {
            assert_eq!(mic_encoding(asked).max_bitrate, sent);
        }
    }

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
