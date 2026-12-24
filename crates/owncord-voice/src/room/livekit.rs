//! The LiveKit room (livekit =0.13.0, D-07). Room options and the key
//! provider follow the interop probe and the current client's native session
//! (J3vb/OwnCord `Client/src-tauri/src/native_voice/session.rs`, AGPL-3.0).

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::{FutureExt, StreamExt};
use livekit::e2ee::key_provider::{KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType, manager::E2eeManager};
use livekit::options::audio::MUSIC_HIGH_QUALITY_STEREO;
use livekit::options::{AudioEncoding, TrackPublishOptions};
use livekit::prelude::{
    LocalAudioTrack, LocalTrack, LocalTrackPublication, Participant, RemoteParticipant,
    RemoteTrack, RemoteTrackPublication, Room, RoomEvent, RoomOptions, TrackKind, TrackPublication,
    TrackSid, TrackSource,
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
    microphone::{self, Microphones},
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

/// Sends everything of this client with the key in `slot`: what is published
/// now, and later, also by the SDK itself after a reconnect. The patched SDK
/// has the sender key index that livekit 0.13 lacks (G-057); it goes by the
/// local tracks, never by an id the server gave.
fn use_slot(room: &Room, provider: &KeyProvider, slot: KeySlot) {
    if let Some(index) = ring_index(provider, slot) {
        room.e2ee_manager().set_send_key_index(index);
    }
}

/// What a room receives.
#[derive(Default)]
struct Receivers {
    microphones: Microphones,
    video: VideoReceiver,
    sounds: SoundReceiver,
}

async fn join(request: RoomRequest) -> Result<Joined, JoinFailed> {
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
    use_slot(&room, &provider, send);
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
        checked.clone(),
        receivers.clone(),
    ));
    Ok(Joined {
        room: Box::new(LiveKitRoom {
            room,
            provider,
            checked,
            receivers,
            forward: Mutex::new(Some(forward)),
        }),
        events: rx,
        rights,
    })
}

/// Which of this client's tracks may take captured media: those whose publish
/// is known to be encrypted (E2E-5). The SDK publishes a track again after a
/// full reconnect, so nothing reaches that new sender before it was checked
/// too. Goes by the tracks' own ids and the SDK's count of publishes: the ids
/// the server gives can repeat.
#[derive(Clone, Default)]
pub(super) struct Checked(Arc<Mutex<Publications>>);

#[derive(Default)]
struct Publications {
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

    fn hold(&self, hold: bool) {
        self.all().held = hold;
    }

    fn is_withdrawn(&self, track: &str) -> bool {
        self.all().withdrawn.contains(track)
    }
}

/// What stands before one track's source.
pub(super) struct Gate {
    track: String,
    checked: Checked,
    e2ee: E2eeManager,
}

impl Gate {
    pub(super) fn new(room: &Room, checked: Checked, track: String) -> Self {
        let e2ee = room.e2ee_manager().clone();
        Self {
            track,
            checked,
            e2ee,
        }
    }

    /// Whether captured media may go to the source now.
    pub(super) fn is_open(&self) -> bool {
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

/// Asks for a published track when this client plays or shows it: a user's
/// microphone, or a camera, screen or shared sound it wants. One that is not
/// encrypted is refused. The signal says so, or which sounds are shared now.
fn subscribe(
    participant: &RemoteParticipant,
    publication: &RemoteTrackPublication,
    receivers: &Receivers,
) -> Option<RoomSignal> {
    let Receivers {
        microphones,
        video,
        sounds,
    } = receivers;
    if let Some(source) = sound::source(participant, publication) {
        return Some(RoomSignal::SharedSounds(sounds.meet(source, publication)));
    }
    if let Some(source) = video::source(participant, publication) {
        return video.meet(source, publication).map(RoomSignal::Video);
    }
    let user = microphone::source(participant, publication)?;
    if !microphones.meet(user, participant, publication) {
        return None;
    }
    if publication.encryption_type() != EncryptionType::Gcm {
        return Some(RoomSignal::RemoteAudioRefused { user: Some(user) });
    }
    publication.set_subscribed(true);
    None
}

/// Ends a publication for its owner; nothing captured reaches it any more.
pub(super) async fn withdraw(room: &Room, gate: &Gate, publication: TrackSid) {
    gate.close();
    unpublish(room, &publication).await;
}

/// Ends a publication of this client, bounded in time.
async fn unpublish(room: &Room, publication: &TrackSid) {
    let participant = room.local_participant();
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, participant.unpublish_track(publication)).await;
}

/// Takes a publication of this client, by the SDK or by [`publish`], when the
/// media server took it encrypted and it is sent encrypted. The patched SDK
/// encrypts every sender, with the call's send slot, before this is asked.
fn check(room: &Room, checked: &Checked, publication: &LocalTrackPublication) -> bool {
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
async fn publish(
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

/// Hands the room's connection events and remote tracks to the engine, asks for the tracks this client plays, and checks what the SDK
/// publishes again.
async fn forward(
    mut events: tokio::sync::mpsc::UnboundedReceiver<RoomEvent>,
    tx: mpsc::Sender<RoomSignal>,
    room: Arc<Room>,
    checked: Checked,
    receivers: Arc<Receivers>,
) {
    let Receivers {
        microphones,
        video,
        sounds,
    } = &*receivers;
    let mut flags = SpeakingFlags::default();
    while let Some(event) = events.recv().await {
        let signal = match event {
            RoomEvent::Reconnecting => RoomSignal::Reconnecting,
            RoomEvent::Reconnected => {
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
                if let Some(user) = microphone::source(&participant, &publication) {
                    microphones.gone(user, &publication);
                    continue;
                }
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
            RoomEvent::LocalTrackPublished { publication, .. } => {
                // One that ended meanwhile has no track any more.
                if check(&room, &checked, &publication) || publication.track().is_none() {
                    continue;
                }
                // Never send media the server took unencrypted.
                unpublish(&room, &publication.sid()).await;
                RoomSignal::Withdrawn
            }
            // After a full reconnect, under a new id.
            RoomEvent::LocalTrackRepublished {
                publication,
                track,
                participant,
                ..
            } => {
                let sid = publication.sid();
                if checked.is_withdrawn(&track.rtc_track().id()) {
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
                let voice = microphone::source(&participant, &publication);
                let (user, sound) = match (shared, voice) {
                    (Some(source), _) => (source.user, Sound::Shared(source.sound)),
                    (None, Some(user)) => (user, Sound::Voice),
                    // Nothing here plays it, or nobody is known to send it.
                    (None, None) => {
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
                    RoomSignal::RemoteAudioRefused { user: Some(user) }
                } else {
                    let newest = match shared {
                        Some(source) => sounds.arrived(source, &publication),
                        None => microphones.arrived(user, &publication),
                    };
                    if !newest {
                        continue;
                    }
                    let channels = if sound.channels() == 2 { 2 } else { 1 };
                    let stream =
                        NativeAudioStream::new(track.rtc_track(), SAMPLE_RATE_I32, channels)
                            // An owned frame: no copy.
                            .map(|frame| frame.data.into_owned());
                    RoomSignal::RemoteAudio(RemoteAudio {
                        sid: Arc::from(publication.sid().to_string()),
                        user,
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
        use_slot(&self.room, &self.provider, slot);
    }

    fn hold(&self, hold: bool) {
        self.checked.hold(hold);
    }

    fn publish_microphone(
        &self,
        bitrate: Option<u32>,
    ) -> BoxFuture<Result<Box<dyn LocalMic>, PublishFailed>> {
        let (room, checked) = (self.room.clone(), self.checked.clone());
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
            publish(&room, &checked, audio, options).await?;
            let gate = Gate::new(&room, checked, track.rtc_track().id());
            Ok(Box::new(LiveKitMic {
                room,
                track,
                sink: Arc::new(SourceSink { source, gate }),
            }) as Box<dyn LocalMic>)
        })
    }

    fn publish_video(
        &self,
        spec: VideoSpec,
    ) -> BoxFuture<Result<Box<dyn LocalVideo>, PublishFailed>> {
        let (room, checked) = (self.room.clone(), self.checked.clone());
        Box::pin(async move {
            let (track, source) = spec.track();
            let video = LocalTrack::Video(track.clone());
            publish(&room, &checked, video, spec.options()).await?;
            let video = LiveKitVideo::new(room, track, source, checked);
            Ok(Box::new(video) as Box<dyn LocalVideo>)
        })
    }

    fn publish_sound(
        &self,
        sound: SharedSound,
    ) -> BoxFuture<Result<Box<dyn LocalSound>, PublishFailed>> {
        let (room, checked) = (self.room.clone(), self.checked.clone());
        Box::pin(async move {
            // Unbuffered, as the microphone: the capture paces it.
            let source = NativeAudioSource::new(AudioSourceOptions::default(), SAMPLE_RATE, 2, 0);
            let track = LocalAudioTrack::create_audio_track(
                sound::track_name(sound),
                RtcAudioSource::Native(source.clone()),
            );
            let audio = LocalTrack::Audio(track.clone());
            publish(&room, &checked, audio, sound_options()).await?;
            stereo::watch(room.local_participant(), track.sid());
            let gate = Gate::new(&room, checked, track.rtc_track().id());
            Ok(Box::new(LiveKitSound {
                room,
                track,
                sink: Arc::new(SourceSink { source, gate }),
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
            withdraw(&self.room, &self.sink.gate, self.track.sid()).await;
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
    track: LocalAudioTrack,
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
            .contains_key(&self.track.sid())
    }

    fn withdraw(self: Box<Self>) -> BoxFuture<()> {
        Box::pin(async move {
            withdraw(&self.room, &self.sink.gate, self.track.sid()).await;
        })
    }
}

/// Feeds an audio track's source while its [`Gate`] is open.
struct SourceSink {
    source: NativeAudioSource,
    gate: Gate,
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
        if !self.gate.is_open() {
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
