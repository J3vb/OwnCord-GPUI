//! The engine task: one call at a time, one room per join attempt.

mod camera;
mod publish_video;
mod share_screen;
mod share_sound;
mod sounds;
#[cfg(test)]
pub(super) use camera::OPEN_LIMIT;

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Duration;

use futures_util::{FutureExt, StreamExt};
use owncord_crypto::KeySlot;
use owncord_proto::{ChannelId, SessionId, UserId};
use owncord_voice_api::{
    CallSecurity, DeviceKind, DeviceReport, DeviceSelection, DeviceStatus, DisconnectReason,
    E2eeFailure, EngineState, KeyRole, OutboundSignal, SharedSound, VideoSource, VideoStage,
    VoiceDirective, VoiceError, VoiceInboundEvent, VoiceOutput, VoiceOutputKind, VoiceOutputSender,
    VoiceOwner, VoiceToken,
};
use tokio::sync::mpsc;
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, DropGuard};
use zeroize::Zeroizing;

use self::camera::{CallCamera, LocalCamera};
use self::publish_video::{CallVideo, RoomVideos};
use self::share_screen::{CallScreen, LocalScreen};
use self::share_sound::{CallShares, RoomShares, Sounds};
use self::sounds::CallSounds;
use super::ring::RingAnnouncer;
use super::speakers::Speakers;
use super::video::{LiveVideo, Own, Video};
use super::{Devices, SessionServers};
use crate::audio::{AudioEvent, AudioIo, MediaEvent, PeerFeed, PeerKey, Sound};
use crate::e2ee::{Action, E2eeMachine, FrameKey, Input};
use crate::room::{
    BoxFuture, JoinFailed, Joined, LocalMic, LocalSound, LocalVideo, MediaRoom, PcmStream,
    PublishFailed, RemoteAudio, Rights, RoomConnector, RoomCounters, RoomRequest, RoomSignal,
    SlotKey, StatsMeter, VideoSignal, VideoSpec, WantedSounds, WantedVideo, signal_url,
};

/// Joins of a call that may fail in a row before it ends, when no room was
/// joined yet.
pub(crate) const MAX_JOIN_TRIES: u32 = 4;

/// How long a room must stay up before a loss starts a fresh rejoin budget.
pub(crate) const STABLE_AFTER: Duration = Duration::from_secs(30);

/// How long after its room was lost a call is joined again, before it ends.
/// Long enough for a restart of the media server or a longer network drop,
/// and a bound on how long the others see a user who is not there (the
/// current client's `livekitReconnect.ts`).
pub(crate) const REJOIN_FOR: Duration = Duration::from_secs(5 * 60);

/// How long the engine waits after a failure of its own before it goes on: a
/// fault that shows at every turn keeps neither the PC nor the log busy.
pub(super) const FAILURE_PAUSE: Duration = Duration::from_secs(1);

/// Rejoins at a short distance before the slow ones.
const FAST_REJOINS: u32 = 5;

/// Wait before the n-th rejoin in a row (n from 1): 3 s, 6 s up to the
/// fifth, then 15 s.
pub(crate) fn rejoin_delay(n: u32) -> Duration {
    Duration::from_secs(match n {
        0 | 1 => 3,
        2..=FAST_REJOINS => 6,
        _ => 15,
    })
}

/// How long the SDK may restore a room's connection before the engine gives
/// that room up and joins a new one (the current client's
/// `roomEventHandlers.ts`).
pub(crate) const RESTORE_WAIT: Duration = Duration::from_secs(10);

/// How often the call's statistics are read and sent.
pub(crate) const STATS_EVERY: Duration = Duration::from_secs(2);

/// Wait before the n-th retry of a first join or a publish (n from 1):
/// 1 s, 2 s, 4 s.
pub(crate) fn retry_delay(n: u32) -> Duration {
    Duration::from_secs(1 << n.saturating_sub(1).min(4))
}

enum Media {
    /// No room: no key yet, or waiting for older rooms to close.
    Idle,
    /// A retry is due at this instant.
    Backoff(Instant),
    /// Join `id` is running; `cancel` ends it.
    Joining { id: u64, cancel: CancellationToken },
    /// In room `id` since `since`.
    Live {
        id: u64,
        room: LiveRoom,
        events: mpsc::Receiver<RoomSignal>,
        since: Instant,
        audio: LiveAudio,
        /// This client's own camera and screen.
        own: Box<RoomVideos>,
        shares: Box<RoomShares>,
        video: Box<LiveVideo>,
        stats: Box<LiveStats>,
        /// The SDK is restoring the connection, until this time at most.
        restoring: Option<Instant>,
    },
}

/// The statistics of a live room.
struct LiveStats {
    meter: StatsMeter,
    /// The next reading; `None` while one runs.
    due: Option<Instant>,
    /// Ends a running reading with the room.
    stop: DropGuard,
}

impl LiveStats {
    fn new(stop: &CancellationToken) -> Self {
        let now = Instant::now();
        Self {
            meter: StatsMeter::new(now),
            due: Some(now + STATS_EVERY),
            stop: stop.child_token().drop_guard(),
        }
    }
}

/// The microphone of a live room.
#[derive(Default)]
enum Mic {
    /// Not published (muted since the join, or no capture path).
    #[default]
    None,
    /// Publishing; `cancel` gives it up.
    Publishing(CancellationToken),
    /// Published; frames flow while unmuted.
    Live(Box<dyn LocalMic>),
    /// Its publication is being ended (the media server withdrew it).
    Withdrawing,
    /// The last `tries` publishes failed. Retried at `retry_at` (after
    /// [`retry_delay`]), up to [`MAX_PUBLISH_TRIES`] in a row; after that
    /// on the next unmute.
    Failed {
        tries: u32,
        retry_at: Option<Instant>,
    },
}

/// Publishes of one room's microphone that may fail in a row before the
/// engine waits for the next unmute.
pub(crate) const MAX_PUBLISH_TRIES: u32 = 4;

/// One remote track being played: its playout ring and its reader task.
struct Track {
    key: PeerKey,
    reader: AbortHandle,
}

/// The audio of a live room: the microphone and the remote tracks.
#[derive(Default)]
struct LiveAudio {
    mic: Mic,
    /// The right to speak was taken away while the microphone was being
    /// published: what comes of it is withdrawn, also when the right is
    /// back by then.
    revoked: bool,
    tracks: HashMap<Arc<str>, Track>,
}

impl LiveAudio {
    /// Stops everything this room's audio feeds: a publish in flight, the
    /// capture into its track, every track reader and playout ring.
    fn release(self, audio: &dyn AudioIo) {
        match self.mic {
            Mic::Publishing(cancel) => cancel.cancel(),
            Mic::Live(_) => audio.attach_microphone(None),
            Mic::None | Mic::Withdrawing | Mic::Failed { .. } => {}
        }
        for track in self.tracks.into_values() {
            track.reader.abort();
            audio.remove_peer(track.key);
        }
    }
}

/// Copies one remote track's decoded audio into its playout ring.
async fn read_track(mut pcm: PcmStream, mut feed: PeerFeed) {
    while let Some(samples) = pcm.next().await {
        // A full ring (nothing playing) drops what does not fit.
        feed.push(&samples);
    }
}

/// A joined room, from the moment its join returns until its close has
/// finished. One dropped with the room still inside (the task unwound, or a
/// close in flight was dropped with the task set) starts the room's close
/// on the runtime, so the media server never keeps a session this client
/// no longer drives.
pub(super) struct LiveRoom(Option<Box<dyn MediaRoom>>);

impl LiveRoom {
    fn set_key(&self, slot: KeySlot, material: &[u8]) -> bool {
        self.0.as_ref().is_some_and(|r| r.set_key(slot, material))
    }

    fn send_with(&self, slot: KeySlot) {
        if let Some(r) = &self.0 {
            r.send_with(slot);
        }
    }

    fn is_open(&self) -> bool {
        self.0.is_some()
    }

    fn publish_microphone(
        &self,
        bitrate: Option<u32>,
    ) -> Option<BoxFuture<Result<Box<dyn LocalMic>, PublishFailed>>> {
        self.0.as_ref().map(|r| r.publish_microphone(bitrate))
    }

    fn publish_video(
        &self,
        spec: VideoSpec,
    ) -> Option<BoxFuture<Result<Box<dyn LocalVideo>, PublishFailed>>> {
        self.0.as_ref().map(|r| r.publish_video(spec))
    }

    fn publish_sound(
        &self,
        sound: SharedSound,
    ) -> Option<BoxFuture<Result<Box<dyn LocalSound>, PublishFailed>>> {
        self.0.as_ref().map(|r| r.publish_sound(sound))
    }

    pub(super) fn receive_video(&self, wanted: WantedVideo) -> Vec<VideoSource> {
        self.0
            .as_ref()
            .map_or_else(Vec::new, |r| r.receive_video(wanted))
    }

    fn receive_sounds(&self, wanted: WantedSounds) {
        if let Some(r) = &self.0 {
            r.receive_sounds(wanted);
        }
    }

    fn counters(&self) -> Option<BoxFuture<Option<RoomCounters>>> {
        self.0.as_ref().map(|r| r.counters())
    }

    /// Closes the room; the room stays inside until the close has finished.
    async fn close(mut self) {
        if let Some(room) = &self.0 {
            room.close().await;
        }
        self.0 = None;
    }
}

impl Drop for LiveRoom {
    fn drop(&mut self) {
        if let Some(room) = self.0.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            drop(runtime.spawn(room.close()));
            drop(room);
        }
    }
}

struct Call {
    owner: VoiceOwner,
    url: url::Url,
    token: VoiceToken,
    machine: E2eeMachine,
    keys: [Option<FrameKey>; 2],
    send: KeySlot,
    secured: bool,
    media: Media,
    /// Joins that failed in a row.
    failures: u32,
    /// A room was joined once in this call: retries are reconnects.
    was_live: bool,
    /// When the call lost its room; kept over rooms that did not last.
    lost_at: Option<Instant>,
    /// The media server takes no microphone from this user now.
    listen_only: bool,
    /// It takes a camera.
    camera_allowed: bool,
    /// It takes a screen.
    screen_allowed: bool,
    video: CallVideo,
    camera: CallCamera,
    screen: CallScreen,
    sounds: CallSounds,
    /// It takes shared sounds.
    sounds_allowed: bool,
    shares: CallShares,
    /// What the server wants the microphone sent with, in bit/s.
    mic_bitrate: Option<u32>,
    /// Self-muted; true from the call's start until a `SetMuted` for it.
    muted: bool,
    /// Self-deafened (also mutes the microphone, as the current client);
    /// true from the call's start until a `SetDeafened` for it.
    deafened: bool,
    /// The voice gate's verdict (`None`: no gate runs).
    verdict: Option<bool>,
    ring: RingAnnouncer,
    /// Who speaks in the call.
    speakers: Speakers,
    /// Failed microphone publishes in a row in the current room.
    publish_tries: u32,
    /// Device classes last reported missing or failed.
    devices_down: Vec<DeviceKind>,
}

impl Call {
    /// Whether `report` says something new: a class already down is not
    /// reported down again.
    fn device_news(&mut self, report: DeviceReport) -> bool {
        let known = self.devices_down.contains(&report.kind);
        let down = matches!(report.status, DeviceStatus::Failed | DeviceStatus::Missing);
        match (known, down) {
            (false, true) => self.devices_down.push(report.kind),
            (true, false) => self.devices_down.retain(|k| *k != report.kind),
            _ => {}
        }
        !(known && down)
    }

    fn key_mut(&mut self, slot: KeySlot) -> &mut Option<FrameKey> {
        let [zero, one] = &mut self.keys;
        match slot {
            KeySlot::Zero => zero,
            KeySlot::One => one,
        }
    }

    /// The microphone sends nothing: muted or deafened.
    fn mic_muted(&self) -> bool {
        self.muted || self.deafened
    }

    /// This client's speaking ring now.
    fn ring_state(&self) -> Option<bool> {
        self.verdict
            .map(|v| v && !self.mic_muted() && !self.listen_only)
    }

    fn slot_keys(&self) -> Vec<SlotKey> {
        [KeySlot::Zero, KeySlot::One]
            .into_iter()
            .zip(&self.keys)
            .filter_map(|(slot, key)| {
                key.as_ref().map(|k| SlotKey {
                    slot,
                    material: Zeroizing::new(k.expose().to_vec()),
                })
            })
            .collect()
    }
}

/// What a join made.
struct Live {
    room: LiveRoom,
    events: mpsc::Receiver<RoomSignal>,
    rights: Rights,
}

/// A finished background future.
enum Done {
    Joined {
        id: u64,
        place: Place,
        result: Result<Live, JoinFailed>,
    },
    /// The microphone publish of room `id` ended.
    Published {
        id: u64,
        result: Result<Box<dyn LocalMic>, PublishFailed>,
    },
    /// The microphone's publication in room `id` ended.
    Withdrawn {
        id: u64,
    },
    /// The publish of this client's camera or screen in room `id` ended.
    VideoPublished {
        id: u64,
        which: Own,
        result: Result<Box<dyn LocalVideo>, PublishFailed>,
    },
    /// The publication of one in room `id` ended.
    VideoWithdrawn {
        id: u64,
        which: Own,
    },
    /// The publish of a shared sound in room `id` ended.
    SharePublished {
        id: u64,
        sound: SharedSound,
        result: Result<Box<dyn LocalSound>, PublishFailed>,
    },
    /// The publication of a shared sound in room `id` ended.
    ShareWithdrawn {
        id: u64,
        sound: SharedSound,
    },
    /// A reading of room `id`'s counters ended.
    Counted {
        id: u64,
        counters: Option<RoomCounters>,
    },
    Closed(Place),
}

/// The media server has one room for each channel.
type Place = (SessionId, ChannelId);

fn place(owner: &VoiceOwner) -> Place {
    (owner.session_id, owner.channel)
}

pub(super) struct EngineTask {
    outputs: VoiceOutputSender,
    connector: Arc<dyn RoomConnector>,
    servers: Arc<dyn SessionServers>,
    audio: Arc<dyn AudioIo>,
    stop: CancellationToken,
    call: Option<Call>,
    /// Whose call started last, to tell them of a failure. It may have ended.
    last: Option<VoiceOwner>,
    /// Joins and closes in flight.
    work: JoinSet<Done>,
    /// Where rooms are not closed yet (joins of ended calls that still run
    /// count). None is joined there meanwhile: the media server would drop
    /// one of the two as a duplicate identity (G-213).
    closing: Vec<Place>,
    next_room: u64,
    video: Video,
    camera: LocalCamera,
    screen: LocalScreen,
    sounds: Sounds,
    /// Remote track readers (see [`read_track`]), video ones too; aborted when their track
    /// ends or their room is left.
    readers: JoinSet<()>,
    /// What the audio side reports (gate verdicts, device failures).
    audio_events: Option<mpsc::Receiver<AudioEvent>>,
    /// Calls started, which names the current one to the audio side.
    calls: u64,
}

fn now() -> std::time::Instant {
    Instant::now().into_std()
}

impl EngineTask {
    pub(super) fn new(
        outputs: VoiceOutputSender,
        connector: Arc<dyn RoomConnector>,
        servers: Arc<dyn SessionServers>,
        devices: Devices,
        stage: VideoStage,
        stop: CancellationToken,
    ) -> Self {
        let Devices {
            audio,
            cameras,
            screens,
            sounds,
        } = devices;
        let audio_events = audio.take_events();
        Self {
            outputs,
            connector,
            servers,
            audio,
            stop,
            call: None,
            last: None,
            work: JoinSet::new(),
            closing: Vec::new(),
            next_room: 0,
            video: Video::new(stage),
            camera: LocalCamera::new(cameras),
            screen: LocalScreen::new(screens),
            sounds: Sounds::new(sounds),
            readers: JoinSet::new(),
            audio_events,
            calls: 0,
        }
    }

    pub(super) async fn run(mut self, mut inbox: mpsc::Receiver<VoiceDirective>) {
        // A panic ends the call and not the engine: the next join works.
        while AssertUnwindSafe(self.turns(&mut inbox))
            .catch_unwind()
            .await
            .is_err()
        {
            self.recover().await;
        }
        inbox.close();
        self.shutdown().await;
    }

    /// Ends the call that a panic broke, with an error.
    async fn recover(&mut self) {
        tracing::error!(target: "owncord_voice", "the voice engine failed, the call ends");
        // The same fault may show again, or have come up in one of these. An
        // end that broke half way has no call any more, but still its sound.
        let ended = catch_unwind(AssertUnwindSafe(|| self.end()));
        if !matches!(ended, Ok(Some(_)))
            && catch_unwind(AssertUnwindSafe(|| self.audio.end_call())).is_err()
        {
            tracing::error!(target: "owncord_voice", "the sound of the call did not end");
        }
        if let Some(owner) = self.last.take() {
            self.failed(owner, VoiceError::Connect, DisconnectReason::ConnectionLost)
                .await;
        }
        tokio::select! {
            () = self.stop.cancelled() => {}
            () = tokio::time::sleep(FAILURE_PAUSE) => {}
        }
    }

    /// Does what comes, until the engine stops.
    async fn turns(&mut self, inbox: &mut mpsc::Receiver<VoiceDirective>) {
        while !self.stop.is_cancelled() {
            let deadline = self.deadline();
            tokio::select! {
                () = self.stop.cancelled() => break,
                directive = inbox.recv() => match directive {
                    Some(d) => self.directive(d).await,
                    None => break,
                },
                Some(done) = self.work.join_next(), if !self.work.is_empty() => {
                    // Every future is wrapped in `catch_unwind` and never
                    // aborted, so a join error does not happen.
                    if let Ok(done) = done {
                        self.done(done).await;
                    }
                }
                signal = room_signal(&mut self.call) => self.room_signal(signal).await,
                () = self.video.changed() => self.want_video(),
                () = self.camera.changed() => {}
                () = self.screen.changed() => {}
                () = self.sounds.changed() => {}
                Some(event) = audio_event(&mut self.audio_events) => self.audio_event(event).await,
                Some(read) = self.readers.join_next(), if !self.readers.is_empty() => {
                    if read.is_err_and(|e| e.is_panic()) {
                        tracing::error!(target: "owncord_voice", "reading a remote track failed");
                    }
                }
                () = sleep_until(deadline) => self.tick().await,
            }
            // The user turned the camera on and its preview closed with that:
            // the end of the preview can arrive here before the order.
            while self.camera_idles()
                && let Ok(d) = inbox.try_recv()
            {
                self.directive(d).await;
            }
            self.share_screen().await;
            self.camera().await;
            self.share_sounds().await;
        }
    }

    // ── Outputs ─────────────────────────────────────────────────────────────

    /// Sends one output, waiting while the queue is full (lossless). Only a
    /// stop ends the wait: then the output is dropped, as nothing reads it.
    async fn emit(&self, owner: VoiceOwner, kind: VoiceOutputKind) {
        tokio::select! {
            biased;
            _ = self.outputs.send(VoiceOutput { owner, kind }) => {}
            () = self.stop.cancelled() => {}
        }
    }

    async fn state(&self, owner: VoiceOwner, state: EngineState) {
        self.emit(owner, VoiceOutputKind::State(state)).await;
    }

    /// Reports `error` and that the call ended.
    async fn failed(&self, owner: VoiceOwner, error: VoiceError, reason: DisconnectReason) {
        self.emit(owner, VoiceOutputKind::Error(error)).await;
        self.state(owner, EngineState::Disconnected(reason)).await;
    }

    // ── Directives ──────────────────────────────────────────────────────────

    fn current(&self, owner: &VoiceOwner) -> bool {
        self.call.as_ref().is_some_and(|c| c.owner == *owner)
    }

    async fn directive(&mut self, directive: VoiceDirective) {
        match directive {
            VoiceDirective::Connect {
                owner,
                url,
                token,
                initial_role,
                devices,
                security,
            } => {
                self.connect(owner, &url, token, initial_role, &devices, &security)
                    .await;
            }
            VoiceDirective::Disconnect { owner, reason } => {
                if self.current(&owner) {
                    self.end();
                    self.state(owner, EngineState::Disconnected(reason)).await;
                }
            }
            VoiceDirective::Signal { owner, event } => {
                if self.current(&owner) {
                    self.note_members(&event);
                    self.note_viewers(&event);
                    self.speaking().await;
                    for input in self.inputs(event) {
                        self.feed(input).await;
                    }
                }
            }
            VoiceDirective::Resumed { owner } => {
                if self.current(&owner) {
                    self.feed(Input::Resumed).await;
                }
            }
            VoiceDirective::PinsChanged { owner, user } => {
                if self.current(&owner) {
                    self.feed(Input::PinsChanged(user)).await;
                }
            }
            VoiceDirective::RefreshToken { owner, token } => {
                if let Some(call) = self.call.as_mut().filter(|c| c.owner == owner) {
                    call.token = token;
                }
            }
            VoiceDirective::SetMicBitrate { owner, bitrate } => {
                if let Some(call) = self.call.as_mut().filter(|c| c.owner == owner) {
                    call.mic_bitrate = Some(bitrate);
                }
            }
            VoiceDirective::SetMuted { owner, muted } => {
                if let Some(call) = self.call.as_mut().filter(|c| c.owner == owner) {
                    call.muted = muted;
                    self.apply_mute().await;
                }
            }
            VoiceDirective::SetDeafened { owner, deafened } => {
                if let Some(call) = self.call.as_mut().filter(|c| c.owner == owner) {
                    call.deafened = deafened;
                    self.audio.set_deafened(deafened);
                    self.apply_mute().await;
                }
            }
            VoiceDirective::SetPeerVolume {
                owner,
                user,
                volume,
            } => {
                if self.current(&owner) {
                    self.audio.set_volume(user, Sound::Voice, volume);
                }
            }
            VoiceDirective::SetPeerVolumes { owner, volumes } => {
                if self.current(&owner) {
                    for (user, volume) in volumes.iter() {
                        self.audio.set_volume(*user, Sound::Voice, *volume);
                    }
                }
            }
            VoiceDirective::Hear { owner, sounds } => {
                if self.current(&owner) {
                    self.hear(&sounds);
                }
            }
            VoiceDirective::ShareScreen { owner, share } => {
                if self.current(&owner) {
                    self.set_screen(share);
                }
            }
            VoiceDirective::ScreenWatched { owner, watched } => {
                if self.current(&owner) {
                    self.screen_watched(watched);
                }
            }
            VoiceDirective::ShareSound {
                owner,
                sound,
                target,
            } => {
                if self.current(&owner) {
                    self.share_sound(sound, target);
                }
            }
            VoiceDirective::SetCamera { owner, on } => {
                if self.current(&owner) {
                    self.set_camera(on);
                }
            }
            VoiceDirective::SetVideoCap { owner, bps } => {
                if let Some(call) = self.call.as_mut().filter(|c| c.owner == owner) {
                    call.video.cap = bps;
                }
            }
            VoiceDirective::SetVideo(settings) => self.camera.settings = settings,
            VoiceDirective::SetDevices(devices) => self.select(&devices),
            VoiceDirective::SetProcessing(p) => self.audio.set_processing(&p),
            VoiceDirective::WatchMicrophone(on) => self.audio.watch_microphone(on),
            _ => {}
        }
    }

    fn select(&mut self, devices: &DeviceSelection) {
        self.audio.select(devices);
        self.camera.device.clone_from(&devices.camera);
    }

    async fn connect(
        &mut self,
        owner: VoiceOwner,
        url: &str,
        token: VoiceToken,
        role: KeyRole,
        devices: &DeviceSelection,
        security: &CallSecurity,
    ) {
        if self.current(&owner) {
            return;
        }
        self.last = Some(owner);
        if let Some(old) = self.call.as_ref().map(|c| c.owner) {
            self.end();
            self.emit(old, VoiceOutputKind::Error(VoiceError::Superseded))
                .await;
        }
        self.select(devices);
        self.state(owner, EngineState::Connecting).await;
        let url = self
            .servers
            .server(owner.session_id)
            .and_then(|server| signal_url(&server, url).ok());
        let Some(url) = url.filter(|_| self.connector.clients_ready()) else {
            return self
                .failed(owner, VoiceError::Connect, DisconnectReason::ConnectionLost)
                .await;
        };
        // The first call loads the graphics driver for both, which can take
        // seconds: side by side, and closing the app does not wait for it.
        let formats =
            futures_util::future::join(self.connector.video_formats(), self.connector.encoders());
        let (decode, encoders) = tokio::select! {
            biased;
            () = self.stop.cancelled() => return,
            found = formats => found,
        };
        let machine = match E2eeMachine::new(security, decode, crate::e2ee::SystemKeys) {
            Ok(m) => m,
            Err(why) => {
                return self
                    .failed(
                        owner,
                        VoiceError::E2ee(why),
                        DisconnectReason::ConnectionLost,
                    )
                    .await;
            }
        };
        self.call = Some(Call {
            owner,
            url,
            token,
            machine,
            keys: [None, None],
            send: KeySlot::Zero,
            secured: false,
            media: Media::Idle,
            failures: 0,
            was_live: false,
            lost_at: None,
            listen_only: false,
            camera_allowed: true,
            screen_allowed: true,
            video: CallVideo::new(security.me, encoders),
            camera: CallCamera::default(),
            screen: CallScreen::default(),
            sounds: CallSounds::default(),
            sounds_allowed: true,
            shares: CallShares::default(),
            mic_bitrate: None,
            // Fail safe: nothing is captured or heard until the client
            // sends the user's state for this call (D-59).
            muted: true,
            deafened: true,
            verdict: None,
            ring: RingAnnouncer::default(),
            speakers: Speakers::new(security.me),
            publish_tries: 0,
            devices_down: Vec::new(),
        });
        self.calls += 1;
        self.audio.start_call(self.calls);
        self.audio.set_muted(true);
        self.audio.set_deafened(true);
        self.feed(Input::JoinStarted { role }).await;
    }

    /// Keeps the speaking rings in step with the call's members and what
    /// they report for themselves.
    fn note_members(&mut self, event: &VoiceInboundEvent) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let channel = call.owner.channel;
        let speakers = &mut call.speakers;
        match event {
            VoiceInboundEvent::State(p) if p.channel == channel => speakers.member(p),
            VoiceInboundEvent::State(p) => speakers.left(p.user),
            VoiceInboundEvent::Left { channel: c, user } if *c == channel => speakers.left(*user),
            VoiceInboundEvent::Roster {
                channel: c,
                participants,
            }
            | VoiceInboundEvent::Resync {
                channel: c,
                participants,
                ..
            } if *c == channel => speakers.roster(participants),
            VoiceInboundEvent::Speaking { user, speaking } => {
                speakers.report(*user, *speaking, Instant::now());
            }
            _ => {}
        }
    }

    /// The machine inputs of one signalling event for the current call.
    fn inputs(&self, event: VoiceInboundEvent) -> Vec<Input> {
        let Some(channel) = self.call.as_ref().map(|c| c.owner.channel) else {
            return Vec::new();
        };
        let users = |list: Vec<owncord_voice_api::VoiceParticipant>| -> Vec<UserId> {
            list.into_iter().map(|p| p.user).collect()
        };
        match event {
            VoiceInboundEvent::State(p) if p.channel == channel => vec![Input::PeerJoined(p.user)],
            // In another channel: no longer in this call.
            VoiceInboundEvent::State(p) => vec![Input::PeerLeft(p.user)],
            VoiceInboundEvent::Left { channel: c, user } if c == channel => {
                vec![Input::PeerLeft(user)]
            }
            VoiceInboundEvent::Roster {
                channel: c,
                participants,
            } if c == channel => vec![Input::Roster(users(participants))],
            VoiceInboundEvent::Resync {
                channel: c,
                participants,
                announces,
                lost,
            } if c == channel => vec![Input::Resync {
                roster: users(participants),
                announces,
                lost,
            }],
            VoiceInboundEvent::Announce(a) => vec![Input::Announce(a)],
            VoiceInboundEvent::Offer(o) => vec![Input::Offer(o)],
            // Token, moves and server-side ends are the orchestrator's: it
            // answers them with Connect or Disconnect.
            _ => Vec::new(),
        }
    }

    // ── E2EE ────────────────────────────────────────────────────────────────

    async fn feed(&mut self, input: Input) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let actions = call.machine.handle(now(), input);
        self.apply(actions).await;
    }

    /// Carries out the machine's actions in order. A key the room refuses,
    /// or a `Failed`, ends the call (E2E-5).
    async fn apply(&mut self, actions: Vec<Action>) {
        for action in actions {
            let Some(call) = self.call.as_mut() else {
                return;
            };
            let owner = call.owner;
            match action {
                Action::Send(frame) => self.emit(owner, VoiceOutputKind::Frame(frame)).await,
                Action::SetKey {
                    slot,
                    material,
                    send,
                } => {
                    let applied = match &call.media {
                        Media::Live { room, .. } => {
                            let ok = room.set_key(slot, material.expose());
                            if ok && send {
                                room.send_with(slot);
                            }
                            ok
                        }
                        _ => true,
                    };
                    *call.key_mut(slot) = Some(material);
                    if send {
                        call.send = slot;
                    }
                    if !applied {
                        return self.fail_closed(E2eeFailure::NoRoomKey).await;
                    }
                }
                Action::SendWith(slot) => {
                    call.send = slot;
                    if let Media::Live { room, .. } = &call.media {
                        room.send_with(slot);
                    }
                }
                Action::ClearKeys => call.keys = [None, None],
                Action::Secured => {
                    call.secured = true;
                    self.join_if_due();
                }
                Action::Peer(peer) => self.emit(owner, VoiceOutputKind::Peer(peer)).await,
                Action::PeerGone(user) => {
                    self.emit(owner, VoiceOutputKind::PeerGone(user)).await;
                }
                Action::Refused { why, .. } => {
                    tracing::debug!(target: "owncord_voice", ?why, "offer refused");
                }
                Action::Failed(why) => return self.fail_closed(why).await,
            }
        }
    }

    async fn fail_closed(&mut self, why: E2eeFailure) {
        if let Some(owner) = self.end() {
            self.failed(
                owner,
                VoiceError::E2ee(why),
                DisconnectReason::ConnectionLost,
            )
            .await;
        }
    }

    // ── Rooms ───────────────────────────────────────────────────────────────

    /// Starts a join when the call is secured, has no room, and every older
    /// room of its channel is closed. Media never flows before the room key is
    /// in place (fail closed).
    fn join_if_due(&mut self) {
        if self.stop.is_cancelled() {
            return;
        }
        let ready = self.connector.clients_ready();
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let place = place(&call.owner);
        if !call.secured || !matches!(call.media, Media::Idle) || self.closing.contains(&place) {
            return;
        }
        let keys = call.slot_keys();
        if keys.is_empty() {
            return;
        }
        self.next_room += 1;
        let id = self.next_room;
        let cancel = self.stop.child_token();
        call.media = Media::Joining {
            id,
            cancel: cancel.clone(),
        };
        if !ready {
            // Signalling clients missing: the join fails like a refused one.
            self.work.spawn(async move {
                Done::Joined {
                    id,
                    place,
                    result: Err(JoinFailed),
                }
            });
            return;
        }
        let join = self.connector.connect(
            RoomRequest {
                url: call.url.clone(),
                token: call.token.clone(),
                keys,
                send: call.send,
            },
            cancel,
            self.stop.clone(),
        );
        self.work.spawn(async move {
            let result = AssertUnwindSafe(join)
                .catch_unwind()
                .await
                .unwrap_or(Err(JoinFailed))
                .map(|joined: Joined| Live {
                    room: LiveRoom(Some(joined.room)),
                    events: joined.events,
                    rights: joined.rights,
                });
            Done::Joined { id, place, result }
        });
    }

    fn close_room(&mut self, place: Place, room: LiveRoom) {
        if !room.is_open() {
            return;
        }
        self.closing.push(place);
        self.work.spawn(async move {
            let _ = AssertUnwindSafe(room.close()).catch_unwind().await;
            Done::Closed(place)
        });
    }

    /// One room fewer is closing in `place`.
    fn closed(&mut self, place: Place) {
        if let Some(at) = self.closing.iter().position(|p| *p == place) {
            self.closing.swap_remove(at);
        }
    }

    /// Ends the current call: machine first (keys wiped), then its room is
    /// closed in the background. Returns the call's owner.
    fn end(&mut self) -> Option<VoiceOwner> {
        let mut call = self.call.take()?;
        drop(call.machine.handle(now(), Input::Ended));
        call.keys = [None, None];
        // At once, not when the room is closed.
        self.camera.stop_sending();
        self.screen.stop();
        match std::mem::replace(&mut call.media, Media::Idle) {
            Media::Live {
                room, audio, video, ..
            } => {
                audio.release(&*self.audio);
                self.video.release(*video);
                self.close_room(place(&call.owner), room);
            }
            Media::Joining { cancel, .. } => {
                // Counted until the join returns; cancelled, it returns at
                // once (after the room it may have made is closed).
                cancel.cancel();
                self.closing.push(place(&call.owner));
            }
            Media::Idle | Media::Backoff(_) => {}
        }
        self.audio.end_call();
        Some(call.owner)
    }

    async fn done(&mut self, done: Done) {
        match done {
            Done::Closed(place) => {
                self.closed(place);
                self.join_if_due();
            }
            Done::Published { id, result } => self.published(id, result).await,
            Done::Withdrawn { id } => self.withdrawn(id),
            Done::VideoPublished { id, which, result } => self.video_published(id, which, result),
            Done::VideoWithdrawn { id, which } => self.video_withdrawn(id, which),
            Done::SharePublished { id, sound, result } => self.share_published(id, sound, result),
            Done::ShareWithdrawn { id, sound } => self.share_withdrawn(id, sound),
            Done::Counted { id, counters } => self.counted(id, counters).await,
            Done::Joined { id, place, result } => {
                // It runs no more: a call that ends now waits for no join.
                let current = self
                    .call
                    .as_mut()
                    .filter(|c| matches!(c.media, Media::Joining { id: j, .. } if j == id))
                    .map(|c| c.media = Media::Idle)
                    .is_some();
                if !current {
                    // A join of an ended call: close what it made.
                    self.closed(place);
                    match result {
                        Ok(live) => self.close_room(place, live.room),
                        Err(JoinFailed) => self.join_if_due(),
                    }
                    return;
                }
                match result {
                    Ok(live) => self.joined(id, live).await,
                    Err(JoinFailed) => self.join_failed().await,
                }
            }
        }
    }

    async fn joined(&mut self, id: u64, live: Live) {
        let Live {
            room,
            events,
            rights,
        } = live;
        let Some(call) = self.call.as_mut() else {
            return;
        };
        // Keys may have changed while the join ran: put the current ones in.
        let mut keyed = true;
        for (slot, key) in [KeySlot::Zero, KeySlot::One].into_iter().zip(&call.keys) {
            if let Some(key) = key {
                keyed &= room.set_key(slot, key.expose());
            }
        }
        room.send_with(call.send);
        call.media = Media::Live {
            id,
            room,
            events,
            since: Instant::now(),
            audio: LiveAudio::default(),
            own: Box::default(),
            shares: Box::default(),
            video: Box::default(),
            stats: Box::new(LiveStats::new(&self.stop)),
            restoring: None,
        };
        // A new room receives none by itself.
        if call.sounds.any() {
            call.want_sounds();
        }
        call.speakers.reset();
        call.was_live = true;
        let owner = call.owner;
        let secured = call.secured;
        if keyed {
            self.state(owner, EngineState::Connected { secured }).await;
            self.rights(id, rights).await;
            self.publish_if_due(false);
            self.want_video();
        } else {
            self.fail_closed(E2eeFailure::NoRoomKey).await;
        }
    }

    // ── Audio ───────────────────────────────────────────────────────────────

    /// Publishes the microphone when the room is live, keyed and secured,
    /// the media server takes a microphone from this user, it is not muted,
    /// and a capture path exists. After a
    /// failure it waits for its retry time unless `now` (an unmute). The
    /// publish runs in the task set; its result comes back as
    /// `Done::Published`.
    fn publish_if_due(&mut self, now: bool) {
        if !self.audio.captures() {
            return;
        }
        let Some(call) = self.call.as_mut() else {
            return;
        };
        if !call.secured || call.mic_muted() || call.listen_only {
            return;
        }
        let Media::Live {
            id, room, audio, ..
        } = &mut call.media
        else {
            return;
        };
        let due = match audio.mic {
            Mic::None => true,
            Mic::Failed { retry_at, .. } => now || retry_at.is_some_and(|at| at <= Instant::now()),
            Mic::Publishing(_) | Mic::Live(_) | Mic::Withdrawing => false,
        };
        if !due {
            return;
        }
        let tries = match audio.mic {
            Mic::Failed { tries, .. } => tries,
            _ => 0,
        };
        let Some(publish) = room.publish_microphone(call.mic_bitrate) else {
            // No publish path in this room: no timed retry either.
            if let Mic::Failed { retry_at, .. } = &mut audio.mic {
                *retry_at = None;
            }
            return;
        };
        let id = *id;
        let cancel = self.stop.child_token();
        audio.mic = Mic::Publishing(cancel.clone());
        audio.revoked = false;
        call.publish_tries = tries;
        self.work.spawn(async move {
            let result = tokio::select! {
                r = AssertUnwindSafe(publish).catch_unwind() => r.unwrap_or(Err(PublishFailed)),
                () = cancel.cancelled() => Err(PublishFailed),
            };
            Done::Published { id, result }
        });
    }

    /// A microphone publish ended. The send slot is set on the room again
    /// (the new track's sender included) before the capture is attached, so
    /// no frame goes out under another slot's key (E2E-5).
    async fn published(&mut self, id: u64, result: Result<Box<dyn LocalMic>, PublishFailed>) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let muted = call.mic_muted();
        let send = call.send;
        let listen_only = call.listen_only;
        let Media::Live {
            id: live,
            room,
            audio,
            ..
        } = &mut call.media
        else {
            return;
        };
        if *live != id || !matches!(audio.mic, Mic::Publishing(_)) {
            return;
        }
        match result {
            // The right to speak went away meanwhile, and the media server
            // dropped the publication with it.
            Ok(mic) if listen_only || audio.revoked => {
                audio.mic = Mic::Live(mic);
                self.withdraw(id);
            }
            Err(PublishFailed) if listen_only => audio.mic = Mic::None,
            Ok(mic) => {
                room.send_with(send);
                mic.set_muted(muted);
                self.audio.attach_microphone(Some(mic.sink()));
                audio.mic = Mic::Live(mic);
                call.publish_tries = 0;
            }
            Err(PublishFailed) => {
                let tries = call.publish_tries + 1;
                call.publish_tries = tries;
                let retry_at =
                    (tries < MAX_PUBLISH_TRIES).then(|| Instant::now() + retry_delay(tries));
                tracing::info!(target: "owncord_voice", tries, "microphone not published");
                audio.mic = Mic::Failed { tries, retry_at };
                // Told once per run of failures.
                if tries == 1 {
                    let owner = call.owner;
                    self.emit(owner, VoiceOutputKind::Error(VoiceError::Microphone))
                        .await;
                }
            }
        }
    }

    /// Ends the publication of room `id`'s live microphone; captured frames
    /// stop here at once. [`Self::withdrawn`] comes after it.
    fn withdraw(&mut self, id: u64) {
        let Some(Call {
            media: Media::Live {
                id: live, audio, ..
            },
            ..
        }) = self.call.as_mut()
        else {
            return;
        };
        if *live != id || !matches!(audio.mic, Mic::Live(_)) {
            return;
        }
        let Mic::Live(mic) = std::mem::replace(&mut audio.mic, Mic::Withdrawing) else {
            return;
        };
        self.audio.attach_microphone(None);
        self.work.spawn(async move {
            let _ = AssertUnwindSafe(mic.withdraw()).catch_unwind().await;
            Done::Withdrawn { id }
        });
    }

    /// The publication is gone: a new one follows when one is due.
    fn withdrawn(&mut self, id: u64) {
        if let Some(Call {
            media: Media::Live {
                id: live, audio, ..
            },
            ..
        }) = self.call.as_mut()
            && *live == id
            && matches!(audio.mic, Mic::Withdrawing)
        {
            audio.mic = Mic::None;
            self.publish_if_due(false);
        }
    }

    /// What the media server takes from this user, at the join and when it
    /// changes. The camera, the screen and the shared sounds follow by
    /// themselves.
    async fn rights(&mut self, id: u64, rights: Rights) {
        if self.is_live_room(id)
            && let Some(call) = self.call.as_mut()
        {
            call.camera_allowed = rights.camera;
            call.screen_allowed = rights.screen;
            call.sounds_allowed = rights.shared_sound;
            self.mic_permission(id, rights.microphone).await;
        }
    }

    /// The media server takes a microphone from this user, or no longer.
    /// Taking the right away also ends the publication there, and giving it
    /// back does not bring it back (the current client's `session.rs`), so
    /// it ends here too and a new one follows.
    async fn mic_permission(&mut self, id: u64, allowed: bool) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        if call.listen_only != allowed {
            return;
        }
        call.listen_only = !allowed;
        if let Media::Live { audio, .. } = &mut call.media {
            audio.revoked |= !allowed && matches!(audio.mic, Mic::Publishing(_));
        }
        let owner = call.owner;
        self.emit(owner, VoiceOutputKind::ListenOnly(!allowed))
            .await;
        if allowed {
            self.publish_if_due(true);
        } else {
            self.withdraw(id);
        }
        self.ring(false).await;
    }

    /// Replaces a live microphone the room no longer holds.
    fn check_microphone(&mut self, id: u64) {
        if let Some(Call {
            media: Media::Live { audio, .. },
            ..
        }) = &self.call
            && let Mic::Live(mic) = &audio.mic
            && !mic.is_published()
        {
            self.withdraw(id);
        }
    }

    /// Applies the call's mute (self-mute or deafen) to the capture and the
    /// track, publishes on an unmute, and reports the ring.
    async fn apply_mute(&mut self) {
        let Some(call) = self.call.as_ref() else {
            return;
        };
        let muted = call.mic_muted();
        self.audio.set_muted(muted);
        if let Media::Live {
            audio: LiveAudio {
                mic: Mic::Live(mic),
                ..
            },
            ..
        } = &call.media
        {
            mic.set_muted(muted);
        }
        if !muted {
            self.publish_if_due(true);
        }
        self.ring(false).await;
    }

    /// Sends the ring report the call has not heard (`repeat`: the repeat
    /// timer fired), and the call's speakers when this changed them.
    async fn ring(&mut self, repeat: bool) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let state = call.ring_state();
        let owner = call.owner;
        if let Some(speaking) = call.ring.update(state, Instant::now(), repeat) {
            self.emit(
                owner,
                VoiceOutputKind::Frame(OutboundSignal::Speak(speaking)),
            )
            .await;
        }
        self.speaking().await;
    }

    /// Tells the client who speaks now, when that changed. Only while in the
    /// room: outside it nobody is heard.
    async fn speaking(&mut self) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        if !matches!(call.media, Media::Live { .. }) {
            return;
        }
        let (own, muted) = (call.ring_state(), call.mic_muted());
        let owner = call.owner;
        if let Some(lit) = call.speakers.update(own, muted, Instant::now()) {
            self.emit(owner, VoiceOutputKind::Speaking(lit)).await;
        }
    }

    // ── Video ───────────────────────────────────────────────────────────────

    /// Asks the live room for the cameras and screens the views want, when
    /// that changed.
    fn want_video(&mut self) {
        if let Some(Call {
            owner,
            video: own,
            media: Media::Live { room, video, .. },
            ..
        }) = self.call.as_mut()
        {
            self.video.ask(owner.session_id, own.me, video, room);
        }
    }

    fn video_signal(&mut self, id: u64, signal: VideoSignal) {
        if let Some(Call {
            owner,
            media: Media::Live {
                id: live, video, ..
            },
            ..
        }) = self.call.as_mut()
            && *live == id
        {
            self.video
                .signal(owner.session_id, video, &mut self.readers, signal);
        }
    }

    // ── Statistics ──────────────────────────────────────────────────────────

    /// Starts reading the live room's counters when that is due.
    fn count_if_due(&mut self) {
        let Some(Call {
            media: Media::Live {
                id, room, stats, ..
            },
            ..
        }) = self.call.as_mut()
        else {
            return;
        };
        if stats.due.is_none_or(|at| at > Instant::now()) {
            return;
        }
        stats.due = None;
        let Some(counters) = room.counters() else {
            return;
        };
        let id = *id;
        let stop = stats.stop.token().clone();
        self.work.spawn(async move {
            let counters = tokio::select! {
                c = AssertUnwindSafe(counters).catch_unwind() => c.unwrap_or(None),
                () = stop.cancelled() => None,
            };
            Done::Counted { id, counters }
        });
    }

    /// A reading ended: the statistics go out, and the next one is planned.
    async fn counted(&mut self, id: u64, counters: Option<RoomCounters>) {
        let Some(Call {
            owner,
            media: Media::Live {
                id: live, stats, ..
            },
            ..
        }) = self.call.as_mut()
        else {
            return;
        };
        if *live != id {
            return;
        }
        let now = Instant::now();
        stats.due = Some(now + STATS_EVERY);
        if let Some(counters) = counters {
            let owner = *owner;
            let stats = stats.meter.next(counters, now);
            self.emit(owner, VoiceOutputKind::Stats(stats)).await;
        }
    }

    async fn audio_event(&mut self, event: AudioEvent) {
        match event {
            AudioEvent::Ring(verdict) => {
                if let Some(call) = self.call.as_mut() {
                    call.verdict = verdict;
                    self.ring(false).await;
                }
            }
            AudioEvent::Device { call, report } => {
                // A report of an earlier call may still be queued.
                if call == self.calls
                    && let Some(call) = self.call.as_mut()
                    && call.device_news(report)
                {
                    let owner = call.owner;
                    self.emit(owner, VoiceOutputKind::Device(report)).await;
                }
            }
        }
    }

    /// A remote microphone or shared sound of room `id` to play: its reader copies
    /// the decoded audio into a playout ring of its own.
    fn remote_audio(&mut self, id: u64, track: RemoteAudio) {
        let Some(Call {
            media: Media::Live {
                id: live, audio, ..
            },
            ..
        }) = self.call.as_mut()
        else {
            return;
        };
        if *live != id {
            return;
        }
        if let Some(old) = audio.tracks.remove(&track.sid) {
            old.reader.abort();
            self.audio.remove_peer(old.key);
        }
        let Some(feed) = self.audio.add_peer(track.user, track.sound) else {
            return;
        };
        let key = feed.key();
        self.audio.media_event(MediaEvent::TrackPlayed {
            user: track.user,
            sound: track.sound,
        });
        let reader = self.readers.spawn(read_track(track.pcm, feed));
        audio.tracks.insert(track.sid, Track { key, reader });
    }

    /// Whether room `id` is the live room of the held call.
    fn is_live_room(&self, id: u64) -> bool {
        matches!(
            self.call.as_ref().map(|c| &c.media),
            Some(Media::Live { id: live, .. }) if *live == id
        )
    }

    /// A remote microphone track that is not encrypted with the call's
    /// scheme: never played (the room already unsubscribed it). Logged once
    /// per track, without the participant (E2E-5).
    fn remote_audio_refused(&mut self, id: u64, user: Option<UserId>) {
        if !self.is_live_room(id) {
            return;
        }
        tracing::warn!("a remote sound is not end-to-end encrypted: not played");
        self.audio.media_event(MediaEvent::TrackRefused { user });
    }

    /// A frame cryptor state of a participant: logged when it failed.
    fn e2ee_state(&mut self, id: u64, user: Option<UserId>, ok: bool, state: &'static str) {
        if !self.is_live_room(id) {
            return;
        }
        if !ok {
            tracing::warn!(state, "a frame cryptor reports a failure");
        }
        self.audio
            .media_event(MediaEvent::E2eeState { user, ok, state });
    }

    fn remote_audio_ended(&mut self, id: u64, sid: &str) {
        let Some(Call {
            media: Media::Live {
                id: live, audio, ..
            },
            ..
        }) = self.call.as_mut()
        else {
            return;
        };
        if *live != id {
            return;
        }
        if let Some(track) = audio.tracks.remove(sid) {
            track.reader.abort();
            self.audio.remove_peer(track.key);
        }
    }

    /// A join failed, or a joined room was lost: try again after a delay
    /// (section 9.2, held calls only). A call that had a room goes on for
    /// [`REJOIN_FOR`] after it lost it, one that never had one for
    /// [`MAX_JOIN_TRIES`] joins.
    async fn join_failed(&mut self) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        call.failures += 1;
        let at = Instant::now();
        let (retry_at, over) = if call.was_live {
            let lost_at = *call.lost_at.get_or_insert(at);
            let retry_at = at + rejoin_delay(call.failures);
            (retry_at, retry_at > lost_at + REJOIN_FOR)
        } else {
            let over = call.failures >= MAX_JOIN_TRIES;
            (at + retry_delay(call.failures), over)
        };
        if over {
            if let Some(owner) = self.end() {
                self.failed(owner, VoiceError::Connect, DisconnectReason::ConnectionLost)
                    .await;
            }
            return;
        }
        call.media = Media::Backoff(retry_at);
        if call.was_live {
            let owner = call.owner;
            self.state(owner, EngineState::Reconnecting).await;
        }
    }

    async fn room_signal(&mut self, signal: (u64, Option<RoomSignal>)) {
        let (id, signal) = signal;
        let signal = match signal {
            Some(RoomSignal::RemoteAudio(track)) => return self.remote_audio(id, track),
            Some(RoomSignal::RemoteAudioEnded { sid }) => {
                return self.remote_audio_ended(id, &sid);
            }
            Some(RoomSignal::RemoteAudioRefused { user }) => {
                return self.remote_audio_refused(id, user);
            }
            Some(RoomSignal::SharedSounds(shared)) => return self.sounds_shared(id, shared).await,
            Some(RoomSignal::Video(signal)) => return self.video_signal(id, signal),
            Some(RoomSignal::E2ee { user, ok, state }) => {
                return self.e2ee_state(id, user, ok, state);
            }
            Some(RoomSignal::Speakers(users)) => {
                if self.is_live_room(id)
                    && let Some(call) = self.call.as_mut()
                {
                    call.speakers.detected(&users, Instant::now());
                    self.speaking().await;
                }
                return;
            }
            Some(RoomSignal::Rights(rights)) => return self.rights(id, rights).await,
            other => other,
        };
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let secured = call.secured;
        let owner = call.owner;
        let Media::Live {
            id: live,
            restoring,
            ..
        } = &mut call.media
        else {
            return;
        };
        if *live != id {
            return;
        }
        match signal {
            Some(RoomSignal::Reconnecting) => {
                restoring.get_or_insert(Instant::now() + RESTORE_WAIT);
                call.speakers.reset();
                self.state(owner, EngineState::Reconnecting).await;
            }
            Some(RoomSignal::Reconnected) => {
                *restoring = None;
                call.speakers.reset();
                self.state(owner, EngineState::Connected { secured }).await;
                self.speaking().await;
                self.check_microphone(id);
                self.restore_videos(id);
                self.check_videos(id);
                self.check_shares(id);
            }
            Some(RoomSignal::Withdrawn) => {
                self.check_microphone(id);
                self.check_videos(id);
                self.check_shares(id);
            }
            Some(RoomSignal::Lost) | None => self.room_lost().await,
            Some(
                RoomSignal::Rights(_)
                | RoomSignal::RemoteAudio(_)
                | RoomSignal::RemoteAudioEnded { .. }
                | RoomSignal::RemoteAudioRefused { .. }
                | RoomSignal::SharedSounds(_)
                | RoomSignal::Video(_)
                | RoomSignal::Speakers(_)
                | RoomSignal::E2ee { .. },
            ) => {}
        }
    }

    /// The live room is gone, or given up: its audio ends, it is closed,
    /// and the call is joined again.
    async fn room_lost(&mut self) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        if let Media::Live {
            room,
            since,
            audio,
            video,
            ..
        } = std::mem::replace(&mut call.media, Media::Idle)
        {
            if since.elapsed() >= STABLE_AFTER {
                call.failures = 0;
                call.lost_at = None;
            }
            let place = place(&call.owner);
            audio.release(&*self.audio);
            self.video.release(*video);
            self.close_room(place, room);
        }
        self.tell_sounds(Vec::new()).await;
        self.join_failed().await;
    }

    // ── Timers ──────────────────────────────────────────────────────────────

    fn deadline(&self) -> Option<Instant> {
        let call = self.call.as_ref()?;
        let machine = call.machine.next_deadline().map(Instant::from_std);
        let backoff = match call.media {
            Media::Backoff(due) => Some(due),
            _ => None,
        };
        // A retry counts only while it can run: a muted microphone or an
        // unsecured call waits for the unmute (which publishes at once),
        // so a retry time already passed must not wake the task again.
        let can_publish =
            call.secured && !call.mic_muted() && !call.listen_only && self.audio.captures();
        let publish = match &call.media {
            _ if !can_publish => None,
            Media::Live {
                audio:
                    LiveAudio {
                        mic: Mic::Failed { retry_at, .. },
                        ..
                    },
                ..
            } => *retry_at,
            _ => None,
        };
        let live = match &call.media {
            Media::Live {
                stats,
                restoring,
                video,
                ..
            } => [
                stats.due,
                call.speakers.deadline(),
                *restoring,
                video.deadline(),
            ],
            _ => [None; 4],
        };
        machine
            .into_iter()
            .chain(backoff)
            .chain(call.ring.deadline())
            .chain(publish)
            .chain(call.own_video_deadline())
            .chain(call.camera_deadline())
            .chain(call.screen_deadline())
            .chain(self.screen_look())
            .chain(call.share_deadline())
            .chain(live.into_iter().flatten())
            .min()
    }

    async fn tick(&mut self) {
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let at = Instant::now();
        if let Media::Backoff(due) = call.media
            && due <= at
        {
            call.media = Media::Idle;
            self.join_if_due();
        } else if let Media::Live {
            restoring: Some(due),
            ..
        } = call.media
            && due <= at
        {
            tracing::info!(target: "owncord_voice", "media connection not restored: joining again");
            self.room_lost().await;
        }
        let machine_due = self
            .call
            .as_ref()
            .and_then(|c| c.machine.next_deadline())
            .is_some_and(|due| Instant::from_std(due) <= at);
        if machine_due {
            self.feed(Input::Tick).await;
        }
        let ring_due = self
            .call
            .as_ref()
            .and_then(|c| c.ring.deadline())
            .is_some_and(|due| due <= at);
        if ring_due {
            self.ring(true).await;
        }
        self.speaking().await;
        self.count_if_due();
        self.publish_if_due(false);
        self.want_video();
    }

    // ── Shutdown ────────────────────────────────────────────────────────────

    /// Ends the call (a running join is cancelled, the room closed) and
    /// joins every join and close still running, side by side; a room that
    /// finishes joining now is closed at once. No outputs: nothing reads
    /// them any more.
    async fn shutdown(&mut self) {
        self.end();
        self.audio.watch_microphone(false);
        self.camera.close().await;
        while let Some(done) = self.work.join_next().await {
            if let Ok(Done::Joined {
                place,
                result: Ok(live),
                ..
            }) = done
            {
                self.close_room(place, live.room);
            }
        }
        self.readers.shutdown().await;
        self.video.close().await;
    }
}

/// The next audio event; pending when the audio side has no queue.
async fn audio_event(events: &mut Option<mpsc::Receiver<AudioEvent>>) -> Option<AudioEvent> {
    match events {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

/// The next signal of the current call's room, tagged with its id; pending
/// while there is no live room.
async fn room_signal(call: &mut Option<Call>) -> (u64, Option<RoomSignal>) {
    match call {
        Some(Call {
            media: Media::Live { id, events, .. },
            ..
        }) => (*id, events.recv().await),
        _ => std::future::pending().await,
    }
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}
