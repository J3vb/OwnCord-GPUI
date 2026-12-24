//! The engine's state handling against a scripted room (no LiveKit server).

mod camera;
mod share_screen;
mod share_sound;
mod sounds;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use livekit::webrtc::prelude::{I420Buffer, VideoFrame};
use owncord_crypto::KeySlot;
use owncord_proto::{ChannelId, RequestId, SessionId, UserId};
use owncord_transport::{AddrPolicy, ServerAddr};
use owncord_voice_api::{
    DeviceKind, DeviceReport, DeviceSelection, DeviceStatus, DisconnectReason, EngineBusy,
    EngineState, JoinAttempt, KeyRole, OutboundSignal, PeerAnnounce, PeerOffer, PeerVolume,
    PictureSize, SharedSound, VOICE_QUEUE_CAPACITY, VideoKind, VideoSource, VideoState,
    VoiceDirective, VoiceEngine, VoiceInboundEvent, VoiceOutput, VoiceOutputKind,
    VoiceOutputReceiver, VoiceOwner, VoiceParticipant, VoiceToken, test_security,
};
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use self::share_screen::FakeScreens;
use self::share_sound::FakeApps;
use super::speakers::SPEAKER_HOLD;
use super::task::{
    MAX_JOIN_TRIES, MAX_PUBLISH_TRIES, REJOIN_FOR, RESTORE_WAIT, STABLE_AFTER, STATS_EVERY,
    rejoin_delay,
};
use super::{Devices, LiveKitEngine, SessionServers};
use crate::app_sound::{Block, SoundSink};
use crate::audio::{AudioEvent, AudioIo, FRAME, FrameSink, NoAudio, PeerFeed, PeerKey, Sound};
use crate::camera::fake::FakeCameras;
use crate::e2ee::{Action, E2eeMachine, Input, KEY_SWITCH_DELAY, ROTATION_INTERVAL, SystemKeys};
use crate::outlets::PictureSink;
use crate::room::{
    BoxFuture, JoinFailed, Joined, LocalMic, LocalSound, LocalVideo, MediaRoom, PublishFailed,
    ROOM_EVENT_CAPACITY, RemoteAudio, Rights, RoomConnector, RoomCounters, RoomRequest, RoomSignal,
    VideoSignal, VideoSpec, WantedSounds, WantedVideo,
};
use crate::video::Encoders;

// ── Scripted room ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
enum Log {
    Join {
        room: u64,
        url: String,
        token: String,
        keys: Vec<(KeySlot, Vec<u8>)>,
        send: KeySlot,
    },
    SetKey {
        room: u64,
        slot: KeySlot,
        key: Vec<u8>,
    },
    SendWith {
        room: u64,
        slot: KeySlot,
    },
    /// This client's media is held back, or no longer.
    Hold {
        room: u64,
        hold: bool,
    },
    Close {
        room: u64,
    },
    Cancelled {
        room: u64,
    },
    /// The room was asked to publish the microphone.
    Publish {
        room: u64,
    },
    /// The publish returned the track.
    Published {
        room: u64,
    },
    MicMuted {
        room: u64,
        muted: bool,
    },
    /// The microphone's publication was ended.
    Withdraw {
        room: u64,
    },
    /// A captured frame reached the room's microphone source.
    Frame {
        room: u64,
    },
    /// The cameras and screens the room was asked for.
    Video {
        room: u64,
        wanted: WantedVideo,
    },
    /// The shared sounds the room was asked for.
    Sounds {
        room: u64,
        wanted: WantedSounds,
    },
    /// The room was asked to publish a shared sound.
    PublishSound {
        room: u64,
        sound: SharedSound,
    },
    /// The publication of a shared sound was ended.
    WithdrawSound {
        room: u64,
        sound: SharedSound,
    },
    /// The room was asked to publish the camera.
    PublishVideo {
        room: u64,
        spec: VideoSpec,
    },
    /// The camera or screen goes on in its publication like this.
    ChangeVideo {
        room: u64,
        spec: VideoSpec,
    },
    /// The camera's publication was ended.
    WithdrawVideo {
        room: u64,
    },
    /// The audio side: capture attached to a track, or detached.
    Attach,
    /// The input volume it was told, in percent.
    Processing(u16),
    Watch(bool),
    Detach,
    AudioMuted(bool),
    /// The engine told the audio side what it learned about remote media.
    Media(crate::audio::MediaEvent),
    AddPeer {
        user: Option<i64>,
        key: PeerKey,
    },
    RemovePeer {
        key: PeerKey,
    },
    StartCall,
    EndCall,
}

/// How the next join ends.
enum Plan {
    Join,
    Fail,
    /// Waits for the test: `true` joins, `false` fails; a cancel ends it.
    Hold(oneshot::Receiver<bool>),
    /// Like `Hold`, but finishes even when cancelled (a join that completes
    /// in the same instant it is given up).
    Stubborn(oneshot::Receiver<bool>),
}

#[derive(Default)]
struct Script {
    log: Mutex<Vec<Log>>,
    not_ready: AtomicBool,
    refuse_keys: AtomicBool,
    rooms: AtomicU64,
    plans: Mutex<VecDeque<Plan>>,
    closes: Mutex<VecDeque<oneshot::Receiver<()>>>,
    publishes: Mutex<VecDeque<oneshot::Receiver<bool>>>,
    events: Mutex<HashMap<u64, mpsc::Sender<RoomSignal>>>,
    /// The bit rate each publish asked for.
    bitrates: Mutex<Vec<Option<u32>>>,
    /// The rooms the user joins take no microphone from them.
    mic_refused: AtomicBool,
    /// The published microphone's publication is gone from its room.
    mic_gone: AtomicBool,
    /// The rooms the user joins take no camera from them.
    camera_refused: AtomicBool,
    screen_refused: AtomicBool,
    /// How the next publishes of the camera end, after the test's word.
    video_publishes: Mutex<VecDeque<oneshot::Receiver<bool>>>,
    /// The published camera's publication is gone from its room.
    video_gone: AtomicBool,
    /// The next change of a video fails.
    video_stuck: AtomicBool,
    /// The rooms the user joins take no shared sound from them.
    sounds_refused: AtomicBool,
    /// How the next publishes of a shared sound end, after the test's word.
    sound_publishes: Mutex<VecDeque<oneshot::Receiver<bool>>>,
    /// The publications of shared sounds are gone from their room.
    sounds_gone: AtomicBool,
    /// The left samples each room's shared sounds got.
    heard: Mutex<Vec<(u64, SharedSound, i16)>>,
    /// The pictures each room's camera track got.
    pictures: Mutex<HashMap<u64, usize>>,
    encoders: Mutex<Encoders>,
    /// The sources a room refuses to receive.
    refused_video: Mutex<Vec<VideoSource>>,
    /// What the next readings of a room's counters answer.
    counters: Mutex<VecDeque<RoomCounters>>,
}

impl Script {
    fn log(&self) -> Vec<Log> {
        self.log.lock().unwrap().clone()
    }

    fn push(&self, entry: Log) {
        self.log.lock().unwrap().push(entry);
    }

    fn plan(&self, plan: Plan) {
        self.plans.lock().unwrap().push_back(plan);
    }

    fn hold(&self) -> oneshot::Sender<bool> {
        let (tx, rx) = oneshot::channel();
        self.plan(Plan::Hold(rx));
        tx
    }

    fn stubborn(&self) -> oneshot::Sender<bool> {
        let (tx, rx) = oneshot::channel();
        self.plan(Plan::Stubborn(rx));
        tx
    }

    /// The next publish waits for the test: `true` publishes.
    fn hold_publish(&self) -> oneshot::Sender<bool> {
        let (tx, rx) = oneshot::channel();
        self.publishes.lock().unwrap().push_back(rx);
        tx
    }

    /// The next publish of the camera waits for the test.
    fn hold_video(&self) -> oneshot::Sender<bool> {
        let (tx, rx) = oneshot::channel();
        self.video_publishes.lock().unwrap().push_back(rx);
        tx
    }

    fn hold_close(&self) -> oneshot::Sender<()> {
        let (tx, rx) = oneshot::channel();
        self.closes.lock().unwrap().push_back(rx);
        tx
    }

    fn joins(&self) -> Vec<u64> {
        self.log()
            .iter()
            .filter_map(|l| match l {
                Log::Join { room, .. } => Some(*room),
                _ => None,
            })
            .collect()
    }

    async fn signal(&self, room: u64, signal: RoomSignal) {
        let tx = self.events.lock().unwrap().get(&room).unwrap().clone();
        tx.send(signal).await.unwrap();
    }
}

#[derive(Clone)]
struct FakeConnector(Arc<Script>);

impl RoomConnector for FakeConnector {
    fn clients_ready(&self) -> bool {
        !self.0.not_ready.load(Ordering::SeqCst)
    }

    fn video_formats(&self) -> BoxFuture<Vec<Arc<str>>> {
        Box::pin(async { vec!["vp8".into(), "vp9".into()] })
    }

    fn encoders(&self) -> BoxFuture<Encoders> {
        let encoders = *self.0.encoders.lock().unwrap();
        Box::pin(async move { encoders })
    }

    fn connect(
        &self,
        request: RoomRequest,
        cancel: CancellationToken,
        _stop: CancellationToken,
    ) -> BoxFuture<Result<Joined, JoinFailed>> {
        let script = self.0.clone();
        let room = script.rooms.fetch_add(1, Ordering::SeqCst) + 1;
        script.push(Log::Join {
            room,
            url: request.url.to_string(),
            token: request.token.0.expose_secret().to_owned(),
            keys: request
                .keys
                .iter()
                .map(|k| (k.slot, k.material.to_vec()))
                .collect(),
            send: request.send,
        });
        let plan = script
            .plans
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Plan::Join);
        Box::pin(async move {
            let join = match plan {
                Plan::Join => true,
                Plan::Fail => false,
                Plan::Hold(rx) => tokio::select! {
                    r = rx => r.unwrap_or(false),
                    () = cancel.cancelled() => {
                        script.push(Log::Cancelled { room });
                        false
                    }
                },
                Plan::Stubborn(rx) => rx.await.unwrap_or(false),
            };
            if !join {
                return Err(JoinFailed);
            }
            let (tx, events) = mpsc::channel(ROOM_EVENT_CAPACITY);
            script.events.lock().unwrap().insert(room, tx);
            Ok(Joined {
                rights: Rights {
                    microphone: !script.mic_refused.load(Ordering::SeqCst),
                    camera: !script.camera_refused.load(Ordering::SeqCst),
                    screen: !script.screen_refused.load(Ordering::SeqCst),
                    shared_sound: !script.sounds_refused.load(Ordering::SeqCst),
                },
                room: Box::new(FakeRoom { room, script }),
                events,
            })
        })
    }
}

struct FakeRoom {
    room: u64,
    script: Arc<Script>,
}

impl MediaRoom for FakeRoom {
    fn set_key(&self, slot: KeySlot, material: &[u8]) -> bool {
        self.script.push(Log::SetKey {
            room: self.room,
            slot,
            key: material.to_vec(),
        });
        !self.script.refuse_keys.load(Ordering::SeqCst)
    }

    fn send_with(&self, slot: KeySlot) {
        self.script.push(Log::SendWith {
            room: self.room,
            slot,
        });
    }

    fn hold(&self, hold: bool) {
        self.script.push(Log::Hold {
            room: self.room,
            hold,
        });
    }

    fn publish_microphone(
        &self,
        bitrate: Option<u32>,
    ) -> BoxFuture<Result<Box<dyn LocalMic>, PublishFailed>> {
        let (script, room) = (self.script.clone(), self.room);
        script.bitrates.lock().unwrap().push(bitrate);
        script.push(Log::Publish { room });
        let gate = script.publishes.lock().unwrap().pop_front();
        Box::pin(async move {
            if let Some(gate) = gate
                && !gate.await.unwrap_or(false)
            {
                return Err(PublishFailed);
            }
            script.push(Log::Published { room });
            Ok(Box::new(FakeMic { room, script }) as Box<dyn LocalMic>)
        })
    }

    fn publish_video(
        &self,
        spec: VideoSpec,
    ) -> BoxFuture<Result<Box<dyn LocalVideo>, PublishFailed>> {
        let (script, room) = (self.script.clone(), self.room);
        script.push(Log::PublishVideo { room, spec });
        let gate = script.video_publishes.lock().unwrap().pop_front();
        Box::pin(async move {
            if let Some(gate) = gate
                && !gate.await.unwrap_or(false)
            {
                return Err(PublishFailed);
            }
            Ok(Box::new(FakeVideo { room, script }) as Box<dyn LocalVideo>)
        })
    }

    fn publish_sound(
        &self,
        sound: SharedSound,
    ) -> BoxFuture<Result<Box<dyn LocalSound>, PublishFailed>> {
        let (script, room) = (self.script.clone(), self.room);
        script.push(Log::PublishSound { room, sound });
        let gate = script.sound_publishes.lock().unwrap().pop_front();
        Box::pin(async move {
            if let Some(gate) = gate
                && !gate.await.unwrap_or(false)
            {
                return Err(PublishFailed);
            }
            Ok(Box::new(FakeSound {
                room,
                sound,
                script,
            }) as Box<dyn LocalSound>)
        })
    }

    fn receive_video(&self, wanted: WantedVideo) -> Vec<VideoSource> {
        let room = self.room;
        self.script.push(Log::Video { room, wanted });
        self.script.refused_video.lock().unwrap().clone()
    }

    fn receive_sounds(&self, wanted: WantedSounds) {
        let room = self.room;
        self.script.push(Log::Sounds { room, wanted });
    }

    fn counters(&self) -> BoxFuture<Option<RoomCounters>> {
        let next = self.script.counters.lock().unwrap().pop_front();
        Box::pin(async move { next })
    }

    fn close(&self) -> BoxFuture<()> {
        let gate = self.script.closes.lock().unwrap().pop_front();
        let (script, room) = (self.script.clone(), self.room);
        Box::pin(async move {
            if let Some(gate) = gate {
                let _ = gate.await;
            }
            script.events.lock().unwrap().remove(&room);
            script.push(Log::Close { room });
        })
    }
}

struct FakeMic {
    room: u64,
    script: Arc<Script>,
}

impl LocalMic for FakeMic {
    fn sink(&self) -> Arc<dyn FrameSink> {
        Arc::new(FakeSource {
            room: self.room,
            script: self.script.clone(),
        })
    }

    fn set_muted(&self, muted: bool) {
        self.script.push(Log::MicMuted {
            room: self.room,
            muted,
        });
    }

    fn is_published(&self) -> bool {
        !self.script.mic_gone.load(Ordering::SeqCst)
    }

    fn withdraw(self: Box<Self>) -> BoxFuture<()> {
        Box::pin(async move {
            self.script.push(Log::Withdraw { room: self.room });
            self.script.mic_gone.store(false, Ordering::SeqCst);
        })
    }
}

#[derive(Clone)]
struct FakeVideo {
    room: u64,
    script: Arc<Script>,
}

impl LocalVideo for FakeVideo {
    fn sink(&self) -> Arc<dyn PictureSink> {
        Arc::new(self.clone())
    }

    fn follow(&self, spec: &VideoSpec) -> bool {
        let (room, spec) = (self.room, *spec);
        self.script.push(Log::ChangeVideo { room, spec });
        !self.script.video_stuck.swap(false, Ordering::SeqCst)
    }

    fn is_published(&self) -> bool {
        !self.script.video_gone.load(Ordering::SeqCst)
    }

    fn withdraw(self: Box<Self>) -> BoxFuture<()> {
        Box::pin(async move {
            self.script.push(Log::WithdrawVideo { room: self.room });
            self.script.video_gone.store(false, Ordering::SeqCst);
        })
    }
}

impl PictureSink for FakeVideo {
    fn picture(&self, _: &VideoFrame<I420Buffer>) {
        *self
            .script
            .pictures
            .lock()
            .unwrap()
            .entry(self.room)
            .or_default() += 1;
    }
}

#[derive(Clone)]
struct FakeSound {
    room: u64,
    sound: SharedSound,
    script: Arc<Script>,
}

impl LocalSound for FakeSound {
    fn sink(&self) -> Arc<dyn SoundSink> {
        Arc::new(self.clone())
    }

    fn is_published(&self) -> bool {
        !self.script.sounds_gone.load(Ordering::SeqCst)
    }

    fn withdraw(self: Box<Self>) -> BoxFuture<()> {
        Box::pin(async move {
            let (room, sound) = (self.room, self.sound);
            self.script.push(Log::WithdrawSound { room, sound });
            self.script.sounds_gone.store(false, Ordering::SeqCst);
        })
    }
}

impl SoundSink for FakeSound {
    fn sound(&self, block: &Block) {
        let mut heard = self.script.heard.lock().unwrap();
        heard.push((self.room, self.sound, block[0]));
    }
}

fn mic_right(allowed: bool) -> RoomSignal {
    RoomSignal::Rights(Rights {
        microphone: allowed,
        ..Rights::ALL
    })
}

struct FakeSource {
    room: u64,
    script: Arc<Script>,
}

impl FrameSink for FakeSource {
    fn capture(&self, _frame: &[i16; FRAME]) {
        self.script.push(Log::Frame { room: self.room });
    }
}

/// An audio side that logs into the script, starts "capturing" into a
/// track the moment it is attached, and plays through a real mixer.
struct FakeAudio {
    script: Arc<Script>,
    control: Mutex<crate::audio::MixerControl>,
    mixer: crate::audio::SharedMixer,
    events: Mutex<Option<mpsc::Receiver<AudioEvent>>>,
    events_tx: mpsc::Sender<AudioEvent>,
    /// How often the engine asked whether it may capture (once per
    /// publish check): a measure of how often its timer fires.
    asked: AtomicU64,
}

impl std::fmt::Debug for FakeAudio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FakeAudio")
    }
}

impl FakeAudio {
    fn new(script: Arc<Script>) -> Arc<Self> {
        let (mixer, control, _) = crate::audio::new_mixer();
        let (events_tx, events) = mpsc::channel(16);
        Arc::new(Self {
            script,
            control: Mutex::new(control),
            mixer,
            events: Mutex::new(Some(events)),
            events_tx,
            asked: AtomicU64::new(0),
        })
    }

    /// One 10 ms mono pull of the mixer, as the output device would.
    fn play(&self) -> Vec<f32> {
        let mut out = vec![0.0; FRAME];
        self.mixer.render(&mut out, 1);
        out
    }
}

impl AudioIo for FakeAudio {
    fn devices(&self) -> Vec<owncord_voice_api::DeviceInfo> {
        Vec::new()
    }
    fn select(&self, _: &DeviceSelection) {}
    fn set_processing(&self, processing: &owncord_voice_api::AudioProcessing) {
        self.script
            .push(Log::Processing(processing.input_volume.percent()));
    }
    fn watch_microphone(&self, on: bool) {
        self.script.push(Log::Watch(on));
    }
    fn set_muted(&self, muted: bool) {
        self.script.push(Log::AudioMuted(muted));
    }
    fn set_deafened(&self, deafened: bool) {
        self.control.lock().unwrap().set_deafened(deafened);
    }
    fn set_volume(&self, user: UserId, sound: Sound, volume: owncord_voice_api::PeerVolume) {
        self.control
            .lock()
            .unwrap()
            .set_gain(user, sound, f32::from(volume.percent()) / 100.0);
    }
    fn captures(&self) -> bool {
        self.asked.fetch_add(1, Ordering::SeqCst);
        true
    }
    fn start_call(&self, _: u64) {
        self.script.push(Log::StartCall);
    }
    fn end_call(&self) {
        self.script.push(Log::EndCall);
    }
    fn attach_microphone(&self, sink: Option<Arc<dyn FrameSink>>) {
        match sink {
            Some(sink) => {
                self.script.push(Log::Attach);
                sink.capture(&[0; FRAME]);
            }
            None => self.script.push(Log::Detach),
        }
    }
    fn add_peer(&self, user: Option<UserId>, sound: Sound) -> Option<PeerFeed> {
        let feed = self.control.lock().unwrap().add(user, sound);
        self.script.push(Log::AddPeer {
            user: user.map(UserId::get),
            key: feed.key(),
        });
        Some(feed)
    }
    fn remove_peer(&self, key: PeerKey) {
        self.control.lock().unwrap().remove(key);
        self.script.push(Log::RemovePeer { key });
    }
    fn media_event(&self, event: crate::audio::MediaEvent) {
        self.script.push(Log::Media(event));
    }
    fn take_events(&self) -> Option<mpsc::Receiver<AudioEvent>> {
        self.events.lock().unwrap().take()
    }
}

/// A remote track whose decoded audio the test sends.
fn remote_track(sid: &str, user: i64) -> (RoomSignal, mpsc::Sender<Vec<i16>>) {
    remote_sound(sid, user, Sound::Voice)
}

fn remote_sound(sid: &str, user: i64, sound: Sound) -> (RoomSignal, mpsc::Sender<Vec<i16>>) {
    let (tx, rx) = mpsc::channel::<Vec<i16>>(64);
    let pcm =
        futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|v| (v, rx)) });
    (
        RoomSignal::RemoteAudio(RemoteAudio {
            sid: Arc::from(sid),
            user: uid(user),
            sound,
            pcm: Box::pin(pcm),
        }),
        tx,
    )
}

#[derive(Debug)]
struct OneServer;

impl SessionServers for OneServer {
    fn server(&self, _session: SessionId) -> Option<ServerAddr> {
        ServerAddr::parse("chat.example.org", AddrPolicy::default()).ok()
    }
}

// ── Harness ─────────────────────────────────────────────────────────────────

fn uid(id: i64) -> UserId {
    UserId::new(id).unwrap()
}

const ME: i64 = 2;

fn owner(attempt: u64) -> VoiceOwner {
    VoiceOwner {
        session_id: SessionId::new(1).unwrap(),
        channel: ChannelId::new(10).unwrap(),
        join_attempt: JoinAttempt(attempt),
        request_id: RequestId::from_random_bytes([attempt as u8; 16]),
    }
}

fn connect(owner: VoiceOwner, role: KeyRole) -> VoiceDirective {
    VoiceDirective::Connect {
        owner,
        url: Arc::from("/livekit"),
        token: VoiceToken(SecretString::from(format!(
            "token-{}",
            owner.join_attempt.0
        ))),
        initial_role: role,
        devices: DeviceSelection::default(),
        security: test_security(uid(ME)),
    }
}

fn signal(owner: VoiceOwner, event: VoiceInboundEvent) -> VoiceDirective {
    VoiceDirective::Signal { owner, event }
}

fn participant(user: i64) -> VoiceParticipant {
    VoiceParticipant {
        channel: ChannelId::new(10).unwrap(),
        user: uid(user),
        muted: false,
        deafened: false,
        server_muted: false,
        server_deafened: false,
        camera: false,
        screenshare: false,
    }
}

struct Harness {
    engine: Arc<LiveKitEngine>,
    out: VoiceOutputReceiver,
    /// Outputs read but not asked for yet.
    kept: VecDeque<VoiceOutput>,
    script: Arc<Script>,
    cameras: FakeCameras,
    screens: FakeScreens,
    apps: FakeApps,
}

impl Harness {
    fn new() -> Self {
        Self::with_audio(Arc::new(NoAudio))
    }

    fn with_audio(audio: Arc<dyn AudioIo>) -> Self {
        Self::with_script(Arc::new(Script::default()), audio)
    }

    fn with_script(script: Arc<Script>, audio: Arc<dyn AudioIo>) -> Self {
        let (cameras, apps) = (FakeCameras::default(), FakeApps::default());
        let screens = FakeScreens::default();
        let (engine, out) = LiveKitEngine::with_connector(
            &tokio::runtime::Handle::current(),
            Arc::new(FakeConnector(script.clone())),
            Arc::new(OneServer),
            Devices {
                audio,
                cameras: Arc::new(cameras.clone()),
                screens: Arc::new(screens.clone()),
                sounds: Arc::new(apps.clone()),
            },
        );
        Self {
            engine,
            out,
            kept: VecDeque::new(),
            script,
            cameras,
            screens,
            apps,
        }
    }

    fn submit(&self, d: VoiceDirective) {
        self.engine.submit(d).unwrap();
    }

    /// Starts `owner`'s call as the client does: the `Connect`, then the
    /// user's controls (unmuted, undeafened); a call starts muted and
    /// deafened in the engine until told otherwise.
    fn start(&self, owner: VoiceOwner, role: KeyRole) {
        self.submit(connect(owner, role));
        self.submit(VoiceDirective::SetMuted {
            owner,
            muted: false,
        });
        self.submit(VoiceDirective::SetDeafened {
            owner,
            deafened: false,
        });
    }

    /// Lets the engine and its joins run until they wait.
    async fn settle(&self) {
        for _ in 0..64 {
            tokio::task::yield_now().await;
        }
    }

    /// Every output so far for `owner`, as short text.
    async fn outputs(&mut self, owner: VoiceOwner) -> Vec<String> {
        self.settle().await;
        while let Some(o) = self.out.try_recv() {
            self.kept.push_back(o);
        }
        let (mine, rest) = std::mem::take(&mut self.kept)
            .into_iter()
            .partition::<Vec<_>, _>(|o| o.owner == owner);
        self.kept = rest.into();
        mine.iter().map(|o| describe(&o.kind)).collect()
    }

    /// Waits (in paused time) for the next output of `owner`.
    async fn next(&mut self, owner: VoiceOwner) -> (String, VoiceOutputKind) {
        if let Some(at) = self.kept.iter().position(|o| o.owner == owner) {
            let o = self.kept.remove(at).unwrap();
            return (describe(&o.kind), o.kind);
        }
        loop {
            let o = tokio::time::timeout(Duration::from_secs(600), self.out.recv())
                .await
                .expect("no output")
                .expect("engine gone");
            if o.owner == owner {
                return (describe(&o.kind), o.kind);
            }
            self.kept.push_back(o);
        }
    }
}

fn describe(kind: &VoiceOutputKind) -> String {
    match kind {
        VoiceOutputKind::Frame(OutboundSignal::Announce { .. }) => "announce".into(),
        VoiceOutputKind::Frame(OutboundSignal::Offer { target, .. }) => {
            format!("offer:{}", target.get())
        }
        VoiceOutputKind::Frame(f) => format!("frame:{f:?}"),
        VoiceOutputKind::State(EngineState::Connected { secured }) => {
            format!("connected:{secured}")
        }
        VoiceOutputKind::State(EngineState::Disconnected(r)) => format!("disconnected:{r:?}"),
        VoiceOutputKind::State(s) => format!("{s:?}").to_lowercase(),
        VoiceOutputKind::Error(e) => format!("error:{e:?}"),
        VoiceOutputKind::Speaking(users) => {
            format!(
                "speaking:{:?}",
                users.iter().map(|u| u.get()).collect::<Vec<_>>()
            )
        }
        VoiceOutputKind::Peer(p) => format!("peer:{}:{:?}", p.user.get(), p.trust),
        other => format!("{other:?}"),
    }
}

fn announce_of(user: i64, kind: &VoiceOutputKind) -> PeerAnnounce {
    let VoiceOutputKind::Frame(frame) = kind else {
        panic!("not a frame: {kind:?}");
    };
    as_peer_announce(user, frame)
}

fn as_peer_announce(user: i64, frame: &OutboundSignal) -> PeerAnnounce {
    let OutboundSignal::Announce {
        public_key,
        signature,
        identity_public_key,
        video_decode,
        key_slots,
        bound_offers,
    } = frame
    else {
        panic!("not an announce: {frame:?}");
    };
    PeerAnnounce {
        user: uid(user),
        public_key: public_key.clone(),
        signature: signature.clone(),
        identity_public_key: Some(identity_public_key.clone()),
        video_decode: video_decode.clone(),
        key_slots: *key_slots,
        bound_offers: *bound_offers,
    }
}

/// A key holder at user 1, driven by hand with the paused clock.
struct Holder {
    m: E2eeMachine,
    frames: Vec<OutboundSignal>,
    key: Vec<u8>,
}

impl Holder {
    fn new() -> Self {
        Self::at(1)
    }

    fn at(user: i64) -> Self {
        let m = E2eeMachine::new(&test_security(uid(user)), Vec::new(), SystemKeys).unwrap();
        let mut h = Self {
            m,
            frames: Vec::new(),
            key: Vec::new(),
        };
        h.handle(Input::JoinStarted {
            role: KeyRole::Holder,
        });
        h
    }

    fn handle(&mut self, input: Input) {
        let now = tokio::time::Instant::now().into_std();
        for action in self.m.handle(now, input) {
            match action {
                Action::Send(f) => self.frames.push(f),
                Action::SetKey { material, .. } => self.key = material.expose().to_vec(),
                Action::Failed(f) => panic!("holder failed: {f:?}"),
                _ => {}
            }
        }
    }

    fn announce(&self) -> PeerAnnounce {
        let a = self
            .frames
            .iter()
            .find(|f| matches!(f, OutboundSignal::Announce { .. }))
            .unwrap();
        as_peer_announce(1, a)
    }

    /// Offers made since the last call, as the member receives them.
    fn take_offers(&mut self) -> Vec<PeerOffer> {
        let frames = std::mem::take(&mut self.frames);
        let (offers, rest): (Vec<_>, Vec<_>) = frames
            .into_iter()
            .partition(|f| matches!(f, OutboundSignal::Offer { .. }));
        self.frames = rest;
        offers
            .into_iter()
            .map(|f| match f {
                OutboundSignal::Offer {
                    encrypted_key, iv, ..
                } => PeerOffer {
                    from: uid(1),
                    encrypted_key,
                    iv,
                },
                _ => unreachable!(),
            })
            .collect()
    }
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod flows {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_holder_joins_with_its_key_once_secured() {
        let mut h = Harness::new();
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        assert_eq!(
            h.outputs(a).await,
            ["connecting", "announce", "connected:true"]
        );
        let log = h.script.log();
        let Log::Join {
            room,
            url,
            token,
            keys,
            send,
        } = &log[0]
        else {
            panic!("{log:?}");
        };
        assert_eq!(url, "wss://chat.example.org/livekit");
        assert_eq!(token, "token-1");
        assert_eq!(*send, KeySlot::Zero);
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].0, KeySlot::Zero);
        // The key is put in again once joined, then the send slot.
        assert_eq!(
            log[1..],
            [
                Log::SetKey {
                    room: *room,
                    slot: KeySlot::Zero,
                    key: keys[0].1.clone(),
                },
                Log::SendWith {
                    room: *room,
                    slot: KeySlot::Zero,
                },
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_member_without_a_key_never_joins_and_fails_closed() {
        let mut h = Harness::new();
        let a = owner(1);
        h.start(a, KeyRole::Member);
        h.submit(signal(
            a,
            VoiceInboundEvent::Roster {
                channel: a.channel,
                participants: vec![participant(1), participant(ME)],
            },
        ));
        let mut seen = Vec::new();
        loop {
            let (text, _) = h.next(a).await;
            let end = text.starts_with("disconnected");
            seen.push(text);
            if end {
                break;
            }
        }
        assert_eq!(
            seen,
            [
                "connecting",
                "announce",
                "announce",
                "error:E2ee(NoRoomKey)",
                "disconnected:ConnectionLost"
            ]
        );
        assert!(h.script.log().is_empty(), "no room before a key");
    }

    /// Somebody who has the key left and the holder's new key does not come:
    /// nothing is sent until it does, and the call does not say secured.
    #[tokio::test(start_paused = true)]
    async fn a_member_that_misses_the_new_key_holds_its_media_until_it_comes() {
        use crate::e2ee::{RESUME_CONFIRM_WAIT, RETRY_OFFER_WAIT};
        let mut h = Harness::new();
        let a = owner(1);
        let mut holder = Holder::new();
        h.start(a, KeyRole::Member);
        assert_eq!(h.next(a).await.0, "connecting");
        let mine = announce_of(ME, &h.next(a).await.1);
        let all = [1, ME, 3];
        holder.handle(Input::Roster(all.map(uid).to_vec()));
        holder.handle(Input::Announce(mine.clone()));
        let mut third = Holder::at(3).announce();
        third.user = uid(3);
        let mut events = vec![
            VoiceInboundEvent::Roster {
                channel: a.channel,
                participants: all.map(participant).to_vec(),
            },
            VoiceInboundEvent::Announce(holder.announce()),
            VoiceInboundEvent::Announce(third),
        ];
        events.extend(
            holder
                .take_offers()
                .into_iter()
                .map(VoiceInboundEvent::Offer),
        );
        for event in events {
            h.submit(signal(a, event));
        }
        assert_eq!(
            h.outputs(a).await,
            ["peer:1:FirstSight", "peer:3:FirstSight", "connected:true"]
        );

        h.submit(signal(
            a,
            VoiceInboundEvent::Left {
                channel: a.channel,
                user: uid(3),
            },
        ));
        h.settle().await;
        tokio::time::advance(RESUME_CONFIRM_WAIT).await;
        h.settle().await;
        let held = |hold| Log::Hold { room: 1, hold };
        assert!(!h.script.log().contains(&held(true)), "it asked again");
        tokio::time::advance(RETRY_OFFER_WAIT).await;
        h.settle().await;
        assert_eq!(h.script.log().last(), Some(&held(true)));
        let seen = h.outputs(a).await;
        assert!(seen.contains(&"connected:false".to_owned()), "{seen:?}");

        holder.handle(Input::Announce(mine));
        for o in holder.take_offers() {
            h.submit(signal(a, VoiceInboundEvent::Offer(o)));
        }
        assert_eq!(h.outputs(a).await, ["connected:true"]);
        assert_eq!(h.script.log().last(), Some(&held(false)));
        h.engine.close().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_member_joins_with_the_offered_key_and_switches_staged_slots() {
        let mut h = Harness::new();
        let a = owner(1);
        let mut holder = Holder::new();
        h.start(a, KeyRole::Member);
        assert_eq!(h.next(a).await.0, "connecting");
        let (_, own) = h.next(a).await;
        let mine = announce_of(ME, &own);

        holder.handle(Input::Roster(vec![uid(1), uid(ME)]));
        holder.handle(Input::Announce(mine));
        let offers = holder.take_offers();
        assert_eq!(offers.len(), 1);

        h.submit(signal(
            a,
            VoiceInboundEvent::Roster {
                channel: a.channel,
                participants: vec![participant(1), participant(ME)],
            },
        ));
        h.submit(signal(a, VoiceInboundEvent::Announce(holder.announce())));
        for o in offers {
            h.submit(signal(a, VoiceInboundEvent::Offer(o)));
        }
        assert_eq!(h.outputs(a).await, ["peer:1:FirstSight", "connected:true"]);
        let Log::Join { room, keys, .. } = &h.script.log()[0] else {
            panic!()
        };
        let room = *room;
        assert_eq!(keys.iter().map(|k| &k.1).collect::<Vec<_>>(), [&holder.key]);

        // Rotation: the next key is staged in the other slot, received with
        // at once and sent with only after the switch delay.
        let first_slot = keys[0].0;
        tokio::time::advance(ROTATION_INTERVAL).await;
        holder.handle(Input::Tick);
        for o in holder.take_offers() {
            h.submit(signal(a, VoiceInboundEvent::Offer(o)));
        }
        h.settle().await;
        let staged = Log::SetKey {
            room,
            slot: first_slot.other(),
            key: holder.key.clone(),
        };
        let log = h.script.log();
        let at = log.iter().position(|l| *l == staged).expect("staged key");
        assert!(!log[at..].iter().any(|l| matches!(l, Log::SendWith { .. })));
        tokio::time::advance(KEY_SWITCH_DELAY).await;
        h.settle().await;
        assert_eq!(
            h.script.log().last(),
            Some(&Log::SendWith {
                room,
                slot: first_slot.other(),
            })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_join_waits_until_the_old_room_is_closed() {
        let mut h = Harness::new();
        let (a, b) = (owner(1), owner(2));
        h.start(a, KeyRole::Holder);
        h.settle().await;
        let slow_close = h.script.hold_close();
        h.start(b, KeyRole::Holder);
        assert_eq!(h.outputs(a).await.last().unwrap(), "error:Superseded");
        assert_eq!(
            h.script.joins(),
            [1],
            "no second room while the first closes"
        );
        slow_close.send(()).unwrap();
        h.settle().await;
        let log = h.script.log();
        let closed = log
            .iter()
            .position(|l| *l == Log::Close { room: 1 })
            .unwrap();
        let joined = log
            .iter()
            .position(|l| matches!(l, Log::Join { room: 2, .. }))
            .unwrap();
        assert!(closed < joined, "{log:?}");
        assert_eq!(
            h.outputs(b).await,
            ["connecting", "announce", "connected:true"]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_join_that_finishes_after_its_call_ended_is_closed_first() {
        let mut h = Harness::new();
        let (a, b) = (owner(1), owner(2));
        let first = h.script.stubborn();
        h.start(a, KeyRole::Holder);
        h.settle().await;
        h.start(b, KeyRole::Holder);
        h.settle().await;
        assert_eq!(h.script.joins(), [1]);
        first.send(true).unwrap();
        h.settle().await;
        let log = h.script.log();
        let closed = log
            .iter()
            .position(|l| *l == Log::Close { room: 1 })
            .unwrap();
        let joined = log
            .iter()
            .position(|l| matches!(l, Log::Join { room: 2, .. }))
            .unwrap();
        assert!(closed < joined, "{log:?}");
        assert!(
            !log.iter().any(|l| matches!(l, Log::SetKey { room: 1, .. })),
            "the stale room gets no key: {log:?}"
        );
        assert!(!h.outputs(a).await.contains(&"connected:true".to_owned()));
        assert_eq!(h.outputs(b).await.last().unwrap(), "connected:true");
    }

    #[tokio::test(start_paused = true)]
    async fn disconnect_closes_the_room_and_later_directives_are_ignored() {
        let mut h = Harness::new();
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        h.submit(VoiceDirective::Disconnect {
            owner: a,
            reason: DisconnectReason::UserLeft,
        });
        h.submit(VoiceDirective::Resumed { owner: a });
        h.submit(VoiceDirective::Resumed { owner: owner(9) });
        assert_eq!(
            h.outputs(a).await,
            [
                "connecting",
                "announce",
                "connected:true",
                "disconnected:UserLeft"
            ]
        );
        assert_eq!(h.script.log().last(), Some(&Log::Close { room: 1 }));
    }

    #[tokio::test(start_paused = true)]
    async fn resumed_announces_again() {
        let mut h = Harness::new();
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        let _ = h.outputs(a).await;
        h.submit(VoiceDirective::Resumed { owner: owner(9) });
        assert!(h.outputs(a).await.is_empty());
        h.submit(VoiceDirective::Resumed { owner: a });
        assert_eq!(h.outputs(a).await, ["announce"]);
    }

    #[tokio::test(start_paused = true)]
    async fn joins_are_refused_without_the_pinned_signalling_clients() {
        let mut h = Harness::new();
        h.script.not_ready.store(true, Ordering::SeqCst);
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        assert_eq!(
            h.outputs(a).await,
            ["connecting", "error:Connect", "disconnected:ConnectionLost"]
        );
        assert!(h.script.log().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_url_off_the_server_host_is_refused() {
        let mut h = Harness::new();
        let a = owner(1);
        let VoiceDirective::Connect {
            owner,
            token,
            initial_role,
            devices,
            security,
            ..
        } = connect(a, KeyRole::Holder)
        else {
            unreachable!()
        };
        h.submit(VoiceDirective::Connect {
            owner,
            url: Arc::from("wss://elsewhere.example/livekit"),
            token,
            initial_role,
            devices,
            security,
        });
        assert_eq!(
            h.outputs(a).await,
            ["connecting", "error:Connect", "disconnected:ConnectionLost"]
        );
        assert!(h.script.log().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_key_the_room_refuses_ends_the_call() {
        let mut h = Harness::new();
        h.script.refuse_keys.store(true, Ordering::SeqCst);
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        assert_eq!(
            h.outputs(a).await,
            [
                "connecting",
                "announce",
                "error:E2ee(NoRoomKey)",
                "disconnected:ConnectionLost"
            ]
        );
        assert_eq!(h.script.log().last(), Some(&Log::Close { room: 1 }));
    }

    #[tokio::test(start_paused = true)]
    async fn a_lost_room_is_joined_again_with_the_latest_token() {
        let mut h = Harness::new();
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        let _ = h.outputs(a).await;
        h.submit(VoiceDirective::RefreshToken {
            owner: a,
            token: VoiceToken(SecretString::from("fresh")),
        });
        h.settle().await;
        h.script.signal(1, RoomSignal::Reconnecting).await;
        h.script.signal(1, RoomSignal::Reconnected).await;
        h.script.signal(1, RoomSignal::Lost).await;
        assert_eq!(
            h.outputs(a).await,
            ["reconnecting", "connected:true", "reconnecting"]
        );
        tokio::time::advance(rejoin_delay(1)).await;
        assert_eq!(h.outputs(a).await, ["connected:true"]);
        let log = h.script.log();
        assert!(log.contains(&Log::Close { room: 1 }));
        let Some(Log::Join { token, keys, .. }) =
            log.iter().find(|l| matches!(l, Log::Join { room: 2, .. }))
        else {
            panic!("{log:?}")
        };
        assert_eq!(token, "fresh");
        assert_eq!(keys.len(), 1);
    }

    /// Runs until the call `owner` ends; what it told, and how long it took.
    async fn until_ended(h: &mut Harness, owner: VoiceOwner) -> (Vec<String>, Duration) {
        let start = tokio::time::Instant::now();
        let mut seen = Vec::new();
        loop {
            let (text, _) = h.next(owner).await;
            let end = text.starts_with("disconnected");
            seen.push(text);
            if end {
                return (seen, start.elapsed());
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_that_never_had_a_room_ends_after_its_tries() {
        let mut h = Harness::new();
        let a = owner(1);
        for _ in 0..=MAX_JOIN_TRIES {
            h.script.plan(Plan::Fail);
        }
        h.start(a, KeyRole::Holder);
        let (seen, took) = until_ended(&mut h, a).await;
        assert_eq!(
            seen,
            [
                "connecting",
                "announce",
                "error:Connect",
                "disconnected:ConnectionLost"
            ]
        );
        assert_eq!(took, Duration::from_secs(1 + 2 + 4));
        assert_eq!(h.script.joins().len(), MAX_JOIN_TRIES as usize);
    }

    /// Whoever ended the room, it is joined again: quickly at first, then
    /// every 15 s, for five minutes.
    #[tokio::test(start_paused = true)]
    async fn a_lost_room_is_joined_again_for_five_minutes() {
        let mut h = Harness::new();
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        let _ = h.outputs(a).await;
        for _ in 0..100 {
            h.script.plan(Plan::Fail);
        }
        h.script.signal(1, RoomSignal::Lost).await;
        h.settle().await;
        let mut joins = Vec::new();
        for second in 1..=60 {
            tokio::time::advance(Duration::from_secs(1)).await;
            h.settle().await;
            if h.script.joins().len() - 1 > joins.len() {
                joins.push(second);
            }
        }
        assert_eq!(joins, [3, 9, 15, 21, 27, 42, 57]);
        let (seen, took) = until_ended(&mut h, a).await;
        let took = took + Duration::from_secs(60);
        assert!(took <= REJOIN_FOR && took + rejoin_delay(9) > REJOIN_FOR);
        assert!(seen.iter().filter(|s| *s == "reconnecting").count() > 15);
        assert_eq!(
            seen[seen.len() - 2..],
            ["error:Connect", "disconnected:ConnectionLost"]
        );
    }

    /// The SDK's own restoring of a connection has a bound; one it restores
    /// in time keeps its room.
    #[tokio::test(start_paused = true)]
    async fn a_connection_the_sdk_does_not_restore_is_replaced() {
        let mut h = Harness::new();
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        let _ = h.outputs(a).await;
        h.script.signal(1, RoomSignal::Reconnecting).await;
        h.settle().await;
        tokio::time::advance(RESTORE_WAIT - Duration::from_secs(1)).await;
        h.script.signal(1, RoomSignal::Reconnected).await;
        h.settle().await;
        tokio::time::advance(RESTORE_WAIT * 2).await;
        h.settle().await;
        assert_eq!(h.script.joins(), [1]);

        h.script.signal(1, RoomSignal::Reconnecting).await;
        h.settle().await;
        // Told again on the way: the time runs from the first.
        tokio::time::advance(RESTORE_WAIT / 2).await;
        h.script.signal(1, RoomSignal::Reconnecting).await;
        h.settle().await;
        tokio::time::advance(RESTORE_WAIT / 2).await;
        h.settle().await;
        assert!(h.script.log().contains(&Log::Close { room: 1 }));
        tokio::time::advance(rejoin_delay(1)).await;
        h.settle().await;
        assert_eq!(h.script.joins(), [1, 2]);
        let seen = h.outputs(a).await;
        assert_eq!(seen.last().map(String::as_str), Some("connected:true"));
    }

    #[tokio::test(start_paused = true)]
    async fn audio_settings_and_the_watch_reach_the_audio_and_close_ends_it() {
        let script = Arc::new(Script::default());
        let h = Harness::with_script(script.clone(), FakeAudio::new(script));
        h.submit(VoiceDirective::SetProcessing(
            owncord_voice_api::AudioProcessing {
                input_volume: owncord_voice_api::PeerVolume::new(40),
                ..Default::default()
            },
        ));
        h.submit(VoiceDirective::WatchMicrophone(true));
        h.settle().await;
        assert_eq!(h.script.log(), [Log::Processing(40), Log::Watch(true)]);
        h.engine.close().await;
        assert_eq!(h.script.log().last(), Some(&Log::Watch(false)));
    }

    #[tokio::test(start_paused = true)]
    async fn close_leaves_the_room_and_joins_a_join_that_still_finishes() {
        let h = Harness::new();
        h.start(owner(1), KeyRole::Holder);
        h.settle().await;
        let held = h.script.stubborn();
        h.start(owner(2), KeyRole::Holder);
        h.settle().await;
        let close = h.engine.close();
        held.send(true).unwrap();
        close.await;
        let log = h.script.log();
        assert!(log.contains(&Log::Close { room: 1 }));
        assert!(log.contains(&Log::Close { room: 2 }), "{log:?}");
        h.engine.close().await;
        assert_eq!(h.engine.submit(connect(owner(3), KeyRole::Holder)), Ok(()));
    }

    #[tokio::test(start_paused = true)]
    async fn close_cancels_a_hung_join_within_the_shutdown_budget() {
        let h = Harness::new();
        let _never = h.script.hold();
        h.start(owner(1), KeyRole::Holder);
        h.settle().await;
        tokio::time::timeout(Duration::from_secs(3), h.engine.close())
            .await
            .expect("close within the app's 3 s budget");
        assert!(h.script.log().contains(&Log::Cancelled { room: 1 }));
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_call_does_not_wait_for_the_hung_join_of_the_old_one() {
        let mut h = Harness::new();
        let (a, b) = (owner(1), owner(2));
        let _never = h.script.hold();
        h.start(a, KeyRole::Holder);
        h.settle().await;
        h.start(b, KeyRole::Holder);
        assert_eq!(
            h.outputs(b).await,
            ["connecting", "announce", "connected:true"]
        );
        let log = h.script.log();
        let cancelled = log
            .iter()
            .position(|l| *l == Log::Cancelled { room: 1 })
            .unwrap();
        let joined = log
            .iter()
            .position(|l| matches!(l, Log::Join { room: 2, .. }))
            .unwrap();
        assert!(cancelled < joined, "{log:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn dropping_the_engine_closes_its_room() {
        let Harness { engine, script, .. } = Harness::new();
        engine.submit(connect(owner(1), KeyRole::Holder)).unwrap();
        for _ in 0..64 {
            tokio::task::yield_now().await;
        }
        drop(engine);
        for _ in 0..64 {
            tokio::task::yield_now().await;
        }
        assert_eq!(script.log().last(), Some(&Log::Close { room: 1 }));
    }

    /// Panics on a mute once armed (a call's start sets mute itself).
    #[derive(Debug, Default)]
    struct PanicOnMute(AtomicBool);

    impl PanicOnMute {
        fn arm(&self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    impl AudioIo for PanicOnMute {
        fn devices(&self) -> Vec<owncord_voice_api::DeviceInfo> {
            Vec::new()
        }
        fn select(&self, _: &DeviceSelection) {}
        fn set_muted(&self, _: bool) {
            assert!(!self.0.load(Ordering::SeqCst), "audio device failure");
        }
        fn set_deafened(&self, _: bool) {}
        fn set_volume(&self, _: UserId, _: Sound, _: owncord_voice_api::PeerVolume) {}
    }

    #[tokio::test(start_paused = true)]
    async fn a_panic_in_the_engine_task_still_closes_the_room() {
        let audio = Arc::new(PanicOnMute::default());
        let h = Harness::with_audio(audio.clone());
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        audio.arm();
        h.submit(VoiceDirective::SetMuted {
            owner: a,
            muted: true,
        });
        h.settle().await;
        assert_eq!(h.script.log().last(), Some(&Log::Close { room: 1 }));
        h.engine.close().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_panic_while_a_close_is_in_flight_still_closes_that_room() {
        let audio = Arc::new(PanicOnMute::default());
        let h = Harness::with_audio(audio.clone());
        let (a, b) = (owner(1), owner(2));
        h.start(a, KeyRole::Holder);
        h.settle().await;
        let _slow = h.script.hold_close();
        h.start(b, KeyRole::Holder);
        h.settle().await;
        assert!(!h.script.log().contains(&Log::Close { room: 1 }));
        audio.arm();
        h.submit(VoiceDirective::SetMuted {
            owner: b,
            muted: true,
        });
        h.settle().await;
        assert!(h.script.log().contains(&Log::Close { room: 1 }));
        h.engine.close().await;
    }

    /// Loses room after room, each `up` after it was joined, until the call
    /// ends or `rooms` were joined. Whether it ended, and after how long.
    async fn lose_rooms(up: Duration, rooms: u64) -> (bool, Duration) {
        let mut h = Harness::new();
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        let _ = h.outputs(a).await;
        let start = tokio::time::Instant::now();
        for room in 1..=rooms {
            tokio::time::advance(up).await;
            h.script.signal(room, RoomSignal::Lost).await;
            for _ in 0..16 {
                h.settle().await;
                if h.script.joins().len() as u64 > room {
                    break;
                }
                tokio::time::advance(Duration::from_secs(1)).await;
            }
            let seen = h.outputs(a).await;
            if seen.iter().any(|o| o.starts_with("disconnected")) {
                return (true, start.elapsed());
            }
        }
        (false, start.elapsed())
    }

    #[tokio::test(start_paused = true)]
    async fn rooms_that_drop_right_after_joining_do_not_extend_the_rejoins() {
        let (ended, took) = lose_rooms(Duration::ZERO, 100).await;
        assert!(ended);
        assert!(took <= REJOIN_FOR + Duration::from_secs(16), "{took:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_room_that_stayed_up_starts_a_fresh_rejoin_budget() {
        let (ended, took) = lose_rooms(STABLE_AFTER, 20).await;
        assert!(!ended);
        assert!(took > REJOIN_FOR * 2);
        assert!(
            took <= (STABLE_AFTER + rejoin_delay(1)) * 20,
            "each loss at the first delay: {took:?}"
        );
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod queue {
    use super::*;

    #[tokio::test]
    async fn a_full_directive_queue_answers_busy_until_the_engine_drains() {
        let h = Harness::new();
        // The engine task has not run yet on this single-threaded runtime.
        for _ in 0..VOICE_QUEUE_CAPACITY {
            h.submit(VoiceDirective::SetDevices(DeviceSelection::default()));
        }
        assert_eq!(
            h.engine
                .submit(VoiceDirective::SetDevices(DeviceSelection::default())),
            Err(EngineBusy)
        );
        h.settle().await;
        assert_eq!(
            h.engine
                .submit(VoiceDirective::SetDevices(DeviceSelection::default())),
            Ok(())
        );
        h.engine.close().await;
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod audio {
    use super::*;

    fn audio_log(script: &Script) -> Vec<Log> {
        script
            .log()
            .into_iter()
            .filter(|l| !matches!(l, Log::Join { .. } | Log::SetKey { .. }))
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn the_microphone_is_published_after_the_join_and_sends_after_its_slot_is_set() {
        let script = Arc::new(Script::default());
        let audio = FakeAudio::new(script.clone());
        let mut h = Harness::with_script(script, audio);
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        assert_eq!(
            h.outputs(a).await,
            ["connecting", "announce", "connected:true"]
        );
        assert_eq!(
            audio_log(&h.script),
            [
                Log::StartCall,
                // The call starts muted and deafened, then gets the user's
                // state: unmuted (still deafened), then undeafened.
                Log::AudioMuted(true),
                Log::AudioMuted(true),
                Log::AudioMuted(false),
                Log::SendWith {
                    room: 1,
                    slot: KeySlot::Zero
                },
                Log::Publish { room: 1 },
                Log::Published { room: 1 },
                Log::SendWith {
                    room: 1,
                    slot: KeySlot::Zero
                },
                Log::MicMuted {
                    room: 1,
                    muted: false
                },
                Log::Attach,
                Log::Frame { room: 1 },
            ]
        );
        h.submit(VoiceDirective::Disconnect {
            owner: a,
            reason: DisconnectReason::UserLeft,
        });
        h.settle().await;
        let log = audio_log(&h.script);
        let tail = &log[log.len() - 3..];
        assert_eq!(tail, [Log::Detach, Log::EndCall, Log::Close { room: 1 }]);
        h.engine.close().await;
    }

    /// E2E-5: the send slot moves while the publish runs; the new track is
    /// put on the current slot before the first captured frame reaches it.
    #[tokio::test(start_paused = true)]
    async fn a_slot_switch_during_the_publish_reaches_the_track_before_any_frame() {
        let script = Arc::new(Script::default());
        let audio = FakeAudio::new(script.clone());
        let mut h = Harness::with_script(script, audio);
        let publish = h.script.hold_publish();
        let a = owner(1);
        let mut holder = Holder::new();
        h.start(a, KeyRole::Member);
        assert_eq!(h.next(a).await.0, "connecting");
        let (_, own) = h.next(a).await;
        holder.handle(Input::Roster(vec![uid(1), uid(ME)]));
        holder.handle(Input::Announce(announce_of(ME, &own)));
        h.submit(signal(
            a,
            VoiceInboundEvent::Roster {
                channel: a.channel,
                participants: vec![participant(1), participant(ME)],
            },
        ));
        h.submit(signal(a, VoiceInboundEvent::Announce(holder.announce())));
        for o in holder.take_offers() {
            h.submit(signal(a, VoiceInboundEvent::Offer(o)));
        }
        assert_eq!(h.outputs(a).await, ["peer:1:FirstSight", "connected:true"]);
        let next_slot = h
            .script
            .log()
            .iter()
            .find_map(|l| match l {
                Log::Join { keys, .. } => Some(keys[0].0.other()),
                _ => None,
            })
            .unwrap();

        tokio::time::advance(ROTATION_INTERVAL).await;
        holder.handle(Input::Tick);
        for o in holder.take_offers() {
            h.submit(signal(a, VoiceInboundEvent::Offer(o)));
        }
        h.settle().await;
        tokio::time::advance(KEY_SWITCH_DELAY).await;
        h.settle().await;
        assert!(
            !h.script
                .log()
                .iter()
                .any(|l| matches!(l, Log::Frame { .. }))
        );

        publish.send(true).unwrap();
        h.settle().await;
        let log = h.script.log();
        let published = log
            .iter()
            .position(|l| *l == Log::Published { room: 1 })
            .unwrap();
        let first_frame = log
            .iter()
            .position(|l| *l == Log::Frame { room: 1 })
            .unwrap();
        let reset = log[published..first_frame].iter().position(|l| {
            *l == Log::SendWith {
                room: 1,
                slot: next_slot,
            }
        });
        assert!(reset.is_some(), "{log:?}");
        h.engine.close().await;
    }

    /// A failed publish is reported once and retried after 1, 2 and 4 s;
    /// after the fourth failure it waits for the next unmute.
    #[tokio::test(start_paused = true)]
    async fn a_failed_publish_is_reported_once_and_retried_with_backoff() {
        let script = Arc::new(Script::default());
        let audio = FakeAudio::new(script.clone());
        let mut h = Harness::with_script(script, audio);
        for _ in 0..MAX_PUBLISH_TRIES {
            h.script.hold_publish().send(false).unwrap();
        }
        let publishes = |h: &Harness| {
            h.script
                .log()
                .iter()
                .filter(|l| matches!(l, Log::Publish { .. }))
                .count()
        };
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        assert_eq!(
            h.outputs(a).await,
            [
                "connecting",
                "announce",
                "connected:true",
                "error:Microphone"
            ]
        );
        assert_eq!(publishes(&h), 1);
        for (n, wait) in [(2, 1), (3, 2), (4, 4)] {
            tokio::time::advance(Duration::from_millis(wait * 1000 - 1)).await;
            h.settle().await;
            assert_eq!(publishes(&h), n - 1, "not before {wait} s");
            tokio::time::advance(Duration::from_millis(1)).await;
            h.settle().await;
            assert_eq!(publishes(&h), n);
        }
        tokio::time::advance(Duration::from_secs(60)).await;
        h.settle().await;
        assert_eq!(publishes(&h), MAX_PUBLISH_TRIES as usize, "given up");
        assert!(h.outputs(a).await.is_empty(), "reported once");
        // The next unmute tries again, and this one is published.
        h.submit(VoiceDirective::SetMuted {
            owner: a,
            muted: true,
        });
        h.submit(VoiceDirective::SetMuted {
            owner: a,
            muted: false,
        });
        h.settle().await;
        assert!(h.script.log().contains(&Log::Frame { room: 1 }));
        h.engine.close().await;
    }

    /// How the microphone's publication went, without the rest.
    fn mic_log(script: &Script) -> Vec<Log> {
        let mut log = script.log();
        log.retain(|l| {
            matches!(
                l,
                Log::Publish { .. } | Log::Attach | Log::Detach | Log::Withdraw { .. }
            )
        });
        log
    }

    /// A moderator's mute takes the right to speak, and with it the
    /// publication; giving it back brings a new one, with the bit rate the
    /// server asked for.
    #[tokio::test(start_paused = true)]
    async fn a_microphone_the_server_withdrew_is_published_again_once_allowed() {
        let script = Arc::new(Script::default());
        let audio = FakeAudio::new(script.clone());
        let mut h = Harness::with_script(script, audio);
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        let _ = h.outputs(a).await;
        h.submit(VoiceDirective::SetMicBitrate {
            owner: a,
            bitrate: 96_000,
        });
        h.script.signal(1, mic_right(true)).await;
        h.script.signal(1, mic_right(false)).await;
        h.script.signal(1, mic_right(false)).await;
        assert_eq!(h.outputs(a).await, ["ListenOnly(true)"]);
        let first = [
            Log::Publish { room: 1 },
            Log::Attach,
            Log::Detach,
            Log::Withdraw { room: 1 },
        ];
        assert_eq!(mic_log(&h.script), first);
        // Unmuting while it may not speak publishes nothing.
        for muted in [true, false] {
            h.submit(VoiceDirective::SetMuted { owner: a, muted });
        }
        tokio::time::advance(Duration::from_secs(60)).await;
        h.settle().await;
        assert_eq!(mic_log(&h.script), first);
        let _ = h.outputs(a).await;

        h.script.signal(1, mic_right(true)).await;
        assert_eq!(h.outputs(a).await, ["ListenOnly(false)"]);
        assert_eq!(
            mic_log(&h.script)[first.len()..],
            [Log::Publish { room: 1 }, Log::Attach]
        );
        assert_eq!(*h.script.bitrates.lock().unwrap(), [None, Some(96_000)]);
        h.engine.close().await;
    }

    /// The right goes away while the microphone is being published, and
    /// comes back: what that publish made is withdrawn, never fed, and a
    /// refused one is no error to report.
    #[tokio::test(start_paused = true)]
    async fn losing_the_right_to_speak_during_a_publish_ends_that_publication() {
        for taken in [true, false] {
            let script = Arc::new(Script::default());
            let audio = FakeAudio::new(script.clone());
            let mut h = Harness::with_script(script, audio);
            let publish = h.script.hold_publish();
            let a = owner(1);
            h.start(a, KeyRole::Holder);
            h.settle().await;
            let _ = h.outputs(a).await;
            h.script.signal(1, mic_right(false)).await;
            h.settle().await;
            publish.send(taken).unwrap();
            assert_eq!(h.outputs(a).await, ["ListenOnly(true)"]);
            assert!(!h.script.log().contains(&Log::Attach));
            assert_eq!(h.script.log().contains(&Log::Withdraw { room: 1 }), taken);
            h.script.signal(1, mic_right(true)).await;
            assert_eq!(h.outputs(a).await, ["ListenOnly(false)"]);
            assert_eq!(mic_log(&h.script).last(), Some(&Log::Attach));
            h.engine.close().await;
        }
    }

    /// The right to speak goes away and is back before the publish returns:
    /// the media server dropped that publication, so another one is made.
    #[tokio::test(start_paused = true)]
    async fn a_right_to_speak_restored_during_a_publish_publishes_again() {
        let script = Arc::new(Script::default());
        let audio = FakeAudio::new(script.clone());
        let mut h = Harness::with_script(script, audio);
        let publish = h.script.hold_publish();
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        let _ = h.outputs(a).await;
        for allowed in [false, true] {
            h.script.signal(1, mic_right(allowed)).await;
            h.settle().await;
        }
        publish.send(true).unwrap();
        h.settle().await;
        assert_eq!(
            h.outputs(a).await,
            ["ListenOnly(true)", "ListenOnly(false)"]
        );
        assert_eq!(
            mic_log(&h.script),
            [
                Log::Publish { room: 1 },
                Log::Detach,
                Log::Withdraw { room: 1 },
                Log::Publish { room: 1 },
                Log::Attach
            ]
        );
        h.engine.close().await;
    }

    /// A user without the right to speak joins listen-only: nothing is
    /// published or tried, and the client is told.
    #[tokio::test(start_paused = true)]
    async fn a_call_without_the_right_to_speak_publishes_nothing() {
        let script = Arc::new(Script::default());
        script.mic_refused.store(true, Ordering::SeqCst);
        let audio = FakeAudio::new(script.clone());
        let mut h = Harness::with_script(script, audio);
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        assert_eq!(
            h.outputs(a).await,
            [
                "connecting",
                "announce",
                "connected:true",
                "ListenOnly(true)"
            ]
        );
        assert!(mic_log(&h.script).is_empty());
        // The next room takes it.
        h.script.mic_refused.store(false, Ordering::SeqCst);
        h.script.signal(1, RoomSignal::Lost).await;
        h.settle().await;
        tokio::time::advance(rejoin_delay(1)).await;
        assert_eq!(
            h.outputs(a).await,
            ["reconnecting", "connected:true", "ListenOnly(false)"]
        );
        assert_eq!(mic_log(&h.script), [Log::Publish { room: 2 }, Log::Attach]);
        h.engine.close().await;
    }

    /// After a full reconnect the SDK publishes the microphone again. One
    /// it could not, or that the room took back, is replaced.
    #[tokio::test(start_paused = true)]
    async fn a_microphone_lost_in_a_reconnect_is_replaced() {
        for ended in [
            &[RoomSignal::Reconnecting, RoomSignal::Reconnected][..],
            &[RoomSignal::Withdrawn][..],
        ] {
            let script = Arc::new(Script::default());
            let audio = FakeAudio::new(script.clone());
            let h = Harness::with_script(script, audio);
            let a = owner(1);
            h.start(a, KeyRole::Holder);
            h.settle().await;
            for gone in [false, true] {
                h.script.mic_gone.store(gone, Ordering::SeqCst);
                for signal in ended {
                    let signal = match signal {
                        RoomSignal::Reconnecting => RoomSignal::Reconnecting,
                        RoomSignal::Reconnected => RoomSignal::Reconnected,
                        _ => RoomSignal::Withdrawn,
                    };
                    h.script.signal(1, signal).await;
                }
                h.settle().await;
                let publishes = 1 + usize::from(gone);
                let seen = mic_log(&h.script);
                let count = |log: &Log| seen.iter().filter(|l| *l == log).count();
                assert_eq!(count(&Log::Publish { room: 1 }), publishes);
                assert_eq!(count(&Log::Attach), publishes);
            }
            h.engine.close().await;
        }
    }

    /// A publish fails and the microphone is muted before its retry: the
    /// retry time passes without waking the engine, nothing is published
    /// while muted, and the unmute publishes once.
    #[tokio::test(start_paused = true)]
    async fn a_publish_retry_waits_quietly_while_muted() {
        let script = Arc::new(Script::default());
        let audio = FakeAudio::new(script.clone());
        let mut h = Harness::with_script(script, audio.clone());
        h.script.hold_publish().send(false).unwrap();
        let publishes = |h: &Harness| {
            h.script
                .log()
                .iter()
                .filter(|l| matches!(l, Log::Publish { .. }))
                .count()
        };
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        assert_eq!(
            h.outputs(a).await,
            [
                "connecting",
                "announce",
                "connected:true",
                "error:Microphone"
            ]
        );
        h.submit(VoiceDirective::SetMuted {
            owner: a,
            muted: true,
        });
        h.settle().await;
        // Well past every retry time.
        tokio::time::advance(Duration::from_secs(30)).await;
        h.settle().await;
        let asked = audio.asked.load(Ordering::SeqCst);
        for _ in 0..10 {
            h.settle().await;
        }
        assert!(
            audio.asked.load(Ordering::SeqCst) - asked <= 1,
            "the engine keeps waking while muted"
        );
        assert_eq!(publishes(&h), 1);
        h.submit(VoiceDirective::SetMuted {
            owner: a,
            muted: false,
        });
        h.settle().await;
        assert_eq!(publishes(&h), 2);
        assert!(h.script.log().contains(&Log::Frame { room: 1 }));
        h.engine.close().await;
    }

    /// A call starts muted and deafened: joined and secured, it publishes
    /// nothing until the client sends both an unmute and an undeafen for it
    /// (D-59), whichever comes first.
    #[tokio::test(start_paused = true)]
    async fn a_new_call_publishes_nothing_until_unmuted_and_undeafened() {
        let script = Arc::new(Script::default());
        let audio = FakeAudio::new(script.clone());
        let mut h = Harness::with_script(script, audio);
        let a = owner(1);
        h.submit(connect(a, KeyRole::Holder));
        assert_eq!(
            h.outputs(a).await,
            ["connecting", "announce", "connected:true"]
        );
        tokio::time::advance(Duration::from_secs(30)).await;
        h.settle().await;
        let published = |h: &Harness| h.script.log().contains(&Log::Publish { room: 1 });
        assert!(!published(&h), "a fresh call stays muted");
        assert_eq!(h.script.log()[..2], [Log::StartCall, Log::AudioMuted(true)]);
        h.submit(VoiceDirective::SetDeafened {
            owner: a,
            deafened: false,
        });
        h.settle().await;
        assert!(!published(&h), "still muted");
        h.submit(VoiceDirective::SetMuted {
            owner: a,
            muted: false,
        });
        h.settle().await;
        assert!(h.script.log().contains(&Log::Frame { room: 1 }));
        h.engine.close().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_muted_call_publishes_on_unmute_and_deafen_mutes_the_microphone() {
        let script = Arc::new(Script::default());
        let audio = FakeAudio::new(script.clone());
        let h = Harness::with_script(script, audio);
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.submit(VoiceDirective::SetMuted {
            owner: a,
            muted: true,
        });
        h.settle().await;
        assert!(!h.script.log().contains(&Log::Publish { room: 1 }));
        h.submit(VoiceDirective::SetMuted {
            owner: a,
            muted: false,
        });
        h.settle().await;
        assert!(h.script.log().contains(&Log::Frame { room: 1 }));
        h.submit(VoiceDirective::SetDeafened {
            owner: a,
            deafened: true,
        });
        h.settle().await;
        let log = h.script.log();
        assert_eq!(
            log[log.len() - 2..],
            [
                Log::AudioMuted(true),
                Log::MicMuted {
                    room: 1,
                    muted: true
                }
            ]
        );
        // Undeafen while still self-muted keeps the microphone muted.
        h.submit(VoiceDirective::SetMuted {
            owner: a,
            muted: true,
        });
        h.submit(VoiceDirective::SetDeafened {
            owner: a,
            deafened: false,
        });
        h.settle().await;
        assert_eq!(
            h.script.log().last(),
            Some(&Log::MicMuted {
                room: 1,
                muted: true
            })
        );
        h.engine.close().await;
    }

    /// Headline edge case 2: a reconnect replaces the room while a remote
    /// track is being played. The old room's reader is stopped and its ring
    /// removed; the same track in the new room plays from a new ring.
    #[tokio::test(start_paused = true)]
    async fn a_lost_room_releases_its_tracks_and_the_new_room_plays_again() {
        let script = Arc::new(Script::default());
        let audio = FakeAudio::new(script.clone());
        let mut h = Harness::with_script(script, audio.clone());
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        h.submit(VoiceDirective::SetPeerVolume {
            owner: a,
            user: uid(7),
            volume: owncord_voice_api::PeerVolume::new(50),
        });
        let (track, pcm) = remote_track("TR_a", 7);
        h.script.signal(1, track).await;
        h.settle().await;
        pcm.send(vec![10_000; 1_440]).await.unwrap();
        h.settle().await;
        let out = audio.play();
        let want = 10_000.0 / 32768.0 * 0.5;
        assert!(out.iter().all(|s| (*s - want).abs() < 1e-6), "{}", out[0]);
        assert!(h.script.log().contains(&Log::AddPeer {
            user: Some(7),
            key: 1
        }));

        // The room is lost mid-stream.
        h.script.signal(1, RoomSignal::Lost).await;
        assert_eq!(
            h.outputs(a).await,
            ["connecting", "announce", "connected:true", "reconnecting"]
        );
        let log = h.script.log();
        assert!(log.contains(&Log::RemovePeer { key: 1 }));
        assert!(log.contains(&Log::Detach));
        assert!(pcm.is_closed(), "the old reader is stopped");

        tokio::time::advance(rejoin_delay(1)).await;
        h.settle().await;
        let (track, pcm) = remote_track("TR_a", 7);
        h.script.signal(2, track).await;
        h.settle().await;
        pcm.send(vec![10_000; 1_440]).await.unwrap();
        h.settle().await;
        assert!(h.script.log().contains(&Log::AddPeer {
            user: Some(7),
            key: 2
        }));
        assert!(h.script.log().contains(&Log::Frame { room: 2 }));
        // Still at the volume set for the call.
        let out = audio.play();
        assert!(out.iter().all(|s| (*s - want).abs() < 1e-6), "{}", out[0]);

        // The track ends: its ring goes, the reader stops.
        h.script
            .signal(
                2,
                RoomSignal::RemoteAudioEnded {
                    sid: Arc::from("TR_a"),
                },
            )
            .await;
        h.settle().await;
        assert_eq!(h.script.log().last(), Some(&Log::RemovePeer { key: 2 }));
        assert!(pcm.is_closed());
        h.engine.close().await;
    }

    /// One microphone a user is played, so everybody has a place in the
    /// mixer.
    #[tokio::test(start_paused = true)]
    async fn a_users_newest_microphone_replaces_the_older_one() {
        let script = Arc::new(Script::default());
        let h = Harness::with_script(script.clone(), FakeAudio::new(script));
        h.start(owner(1), KeyRole::Holder);
        h.settle().await;
        let mut readers = Vec::new();
        for n in 1..=3 {
            let (track, pcm) = remote_track(&format!("TR_{n}"), 7);
            h.script.signal(1, track).await;
            readers.push(pcm);
        }
        // Shared sound and other users have places of their own.
        let (music, _music) = remote_sound("TR_m", 7, Sound::Shared(SharedSound::Music));
        h.script.signal(1, music).await;
        let (other, _other) = remote_track("TR_o", 8);
        h.script.signal(1, other).await;
        h.settle().await;
        let log = h.script.log();
        let removed: Vec<_> = log
            .iter()
            .filter_map(|l| match l {
                Log::RemovePeer { key } => Some(*key),
                _ => None,
            })
            .collect();
        assert_eq!(removed, [1, 2]);
        let closed: Vec<_> = readers.iter().map(mpsc::Sender::is_closed).collect();
        assert_eq!(closed, [true, true, false]);
        h.engine.close().await;
    }

    #[tokio::test(start_paused = true)]
    async fn an_unencrypted_remote_track_is_never_played_and_cryptor_states_are_passed_on() {
        use crate::audio::MediaEvent;
        let script = Arc::new(Script::default());
        let audio = FakeAudio::new(script.clone());
        let h = Harness::with_script(script, audio.clone());
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        // The room refused a track the publisher did not encrypt.
        h.script
            .signal(
                1,
                RoomSignal::RemoteAudioRefused {
                    user: UserId::new(7),
                },
            )
            .await;
        h.settle().await;
        let log = h.script.log();
        assert!(log.contains(&Log::Media(MediaEvent::TrackRefused {
            user: UserId::new(7)
        })));
        assert!(!log.iter().any(|l| matches!(l, Log::AddPeer { .. })));
        // An encrypted track plays and is reported as such.
        let (track, _pcm) = remote_track("TR_ok", 7);
        h.script.signal(1, track).await;
        h.script
            .signal(
                1,
                RoomSignal::E2ee {
                    user: UserId::new(7),
                    ok: false,
                    state: "decryption_failed",
                },
            )
            .await;
        h.settle().await;
        let log = h.script.log();
        assert!(log.contains(&Log::Media(MediaEvent::TrackPlayed {
            user: UserId::new(7),
            sound: Sound::Voice,
        })));
        assert!(log.contains(&Log::Media(MediaEvent::E2eeState {
            user: UserId::new(7),
            ok: false,
            state: "decryption_failed"
        })));
        h.engine.close().await;
    }

    #[tokio::test(start_paused = true)]
    async fn the_gate_verdict_is_reported_as_the_speaking_ring() {
        let script = Arc::new(Script::default());
        let audio = FakeAudio::new(script.clone());
        let mut h = Harness::with_script(script, audio.clone());
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        let speak = |on: bool| format!("frame:{:?}", OutboundSignal::Speak(Some(on)));
        // No gate: no verdict, nothing sent.
        audio.events_tx.send(AudioEvent::Ring(None)).await.unwrap();
        audio
            .events_tx
            .send(AudioEvent::Ring(Some(false)))
            .await
            .unwrap();
        assert_eq!(
            h.outputs(a).await,
            ["connecting", "announce", "connected:true"]
        );
        audio
            .events_tx
            .send(AudioEvent::Ring(Some(true)))
            .await
            .unwrap();
        let lit = format!("speaking:[{ME}]");
        assert_eq!(h.outputs(a).await, [speak(true), lit]);
        // Repeated every second while lit.
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(h.outputs(a).await, [speak(true)]);
        // A mute darkens the ring.
        h.submit(VoiceDirective::SetMuted {
            owner: a,
            muted: true,
        });
        assert_eq!(h.outputs(a).await, [speak(false), "speaking:[]".to_owned()]);
        tokio::time::advance(Duration::from_secs(3)).await;
        assert!(h.outputs(a).await.is_empty(), "silence is not repeated");
        // A device that cannot open is reported to the call, once; a late
        // report of an earlier call is not.
        for (call, status) in [
            (0, DeviceStatus::Switched),
            (1, DeviceStatus::Missing),
            (1, DeviceStatus::Failed),
            (1, DeviceStatus::Working),
        ] {
            let kind = DeviceKind::AudioInput;
            let report = DeviceReport { kind, status };
            let event = AudioEvent::Device { call, report };
            audio.events_tx.send(event).await.unwrap();
        }
        assert_eq!(
            h.outputs(a).await,
            [
                "Device(DeviceReport { kind: AudioInput, status: Missing })",
                "Device(DeviceReport { kind: AudioInput, status: Working })"
            ]
        );
        h.engine.close().await;
    }
    /// Headline edge case 1: the room is lost while someone speaks. The ring
    /// does not stay lit from before, and the same speaker is told again in
    /// the new room.
    #[tokio::test(start_paused = true)]
    async fn others_speaking_is_told_while_in_the_room_and_again_after_a_rejoin() {
        let mut h = Harness::new();
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.submit(signal(
            a,
            VoiceInboundEvent::Roster {
                channel: a.channel,
                participants: vec![participant(ME), participant(7), participant(8)],
            },
        ));
        h.settle().await;
        h.outputs(a).await;
        h.script
            .signal(1, RoomSignal::Speakers(vec![uid(7), uid(99)]))
            .await;
        assert_eq!(h.outputs(a).await, ["speaking:[7]"], "99 is not in it");
        // A member's own report replaces the detection.
        h.submit(signal(
            a,
            VoiceInboundEvent::Speaking {
                user: uid(8),
                speaking: Some(true),
            },
        ));
        assert_eq!(h.outputs(a).await, ["speaking:[7, 8]"]);
        // Muted: dark at once.
        h.submit(signal(
            a,
            VoiceInboundEvent::State(VoiceParticipant {
                server_muted: true,
                ..participant(8)
            }),
        ));
        assert_eq!(h.outputs(a).await, ["speaking:[7]"]);
        // Silent: dark after the hold, by the timer alone.
        h.script.signal(1, RoomSignal::Speakers(vec![])).await;
        assert!(h.outputs(a).await.is_empty(), "held");
        tokio::time::advance(SPEAKER_HOLD).await;
        assert_eq!(h.outputs(a).await, ["speaking:[]"]);

        h.script.signal(1, RoomSignal::Speakers(vec![uid(7)])).await;
        assert_eq!(h.outputs(a).await, ["speaking:[7]"]);
        h.script.signal(1, RoomSignal::Lost).await;
        assert_eq!(h.outputs(a).await, ["reconnecting"]);
        tokio::time::advance(rejoin_delay(1)).await;
        assert_eq!(h.outputs(a).await, ["connected:true"]);
        h.script.signal(2, RoomSignal::Speakers(vec![uid(7)])).await;
        assert_eq!(h.outputs(a).await, ["speaking:[7]"]);
        h.engine.close().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_reconnected_room_tells_again_who_speaks_from_what_it_heard_since() {
        let mut h = Harness::new();
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.submit(signal(
            a,
            VoiceInboundEvent::Roster {
                channel: a.channel,
                participants: vec![participant(ME), participant(7), participant(8)],
            },
        ));
        h.settle().await;
        h.outputs(a).await;
        h.script.signal(1, RoomSignal::Speakers(vec![uid(7)])).await;
        assert_eq!(h.outputs(a).await, ["speaking:[7]"]);
        h.script.signal(1, RoomSignal::Reconnecting).await;
        assert_eq!(h.outputs(a).await, ["reconnecting"]);
        h.submit(signal(
            a,
            VoiceInboundEvent::Speaking {
                user: uid(8),
                speaking: Some(true),
            },
        ));
        h.outputs(a).await;
        h.script.signal(1, RoomSignal::Reconnected).await;
        assert_eq!(h.outputs(a).await, ["connected:true"], "nobody yet");
        h.script.signal(1, RoomSignal::Speakers(vec![uid(8)])).await;
        assert_eq!(h.outputs(a).await, ["speaking:[8]"], "7 is not lit again");
        h.engine.close().await;
    }

    #[tokio::test(start_paused = true)]
    async fn statistics_are_read_every_two_seconds_in_the_live_room_only() {
        let mut h = Harness::new();
        h.script.counters.lock().unwrap().extend([
            RoomCounters {
                rtt_ms: Some(23),
                audio_bytes_sent: 8_000,
                ..RoomCounters::default()
            },
            RoomCounters::default(),
        ]);
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        h.outputs(a).await;
        tokio::time::advance(STATS_EVERY).await;
        h.settle().await;
        let (_, VoiceOutputKind::Stats(stats)) = h.next(a).await else {
            panic!("no statistics");
        };
        assert_eq!(stats.rtt_ms, Some(23));
        assert_eq!(stats.audio_send_bps, 32_000);
        // The room is gone: no more readings.
        h.script.signal(1, RoomSignal::Lost).await;
        h.script.hold();
        assert_eq!(h.outputs(a).await, ["reconnecting"]);
        tokio::time::advance(STATS_EVERY).await;
        h.outputs(a).await;
        assert_eq!(h.script.counters.lock().unwrap().len(), 1, "not read");
        h.engine.close().await;
    }

    #[tokio::test(start_paused = true)]
    async fn saved_volumes_of_many_people_count_for_who_joins_later() {
        let script = Arc::new(Script::default());
        let audio = FakeAudio::new(script.clone());
        let h = Harness::with_script(script, audio.clone());
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.submit(VoiceDirective::SetPeerVolumes {
            owner: a,
            volumes: (2..2_000)
                .map(|u| (uid(u), PeerVolume::new(if u == 7 { 50 } else { 0 })))
                .collect(),
        });
        h.settle().await;
        let (track, pcm) = remote_track("TR_a", 7);
        h.script.signal(1, track).await;
        h.settle().await;
        pcm.send(vec![10_000; 1_440]).await.unwrap();
        h.settle().await;
        let want = 10_000.0 / 32768.0 * 0.5;
        assert!(audio.play().iter().all(|s| (*s - want).abs() < 1e-6));
        h.engine.close().await;
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod video {
    use livekit::webrtc::prelude::{I420Buffer, VideoFrame, VideoRotation};

    use super::super::video::LESS_AFTER;
    use super::*;
    use crate::video::Frame;

    fn camera(user: i64) -> VideoSource {
        VideoSource {
            user: uid(user),
            kind: VideoKind::Camera,
        }
    }

    const TILE: PictureSize = PictureSize {
        width: 320,
        height: 192,
    };

    /// A room and what was asked of it, in source order.
    type Asked = (u64, Vec<(VideoSource, Option<PictureSize>)>);

    fn asked(script: &Script) -> Vec<Asked> {
        script
            .log()
            .into_iter()
            .filter_map(|l| match l {
                Log::Video { room, wanted } => {
                    let mut wanted: Vec<_> = wanted.into_iter().collect();
                    wanted.sort_by_key(|(source, _)| *source);
                    Some((room, wanted))
                }
                _ => None,
            })
            .collect()
    }

    /// A remote video track whose decoded frames the test sends.
    fn track(sid: &str, source: VideoSource) -> (RoomSignal, mpsc::Sender<Frame>) {
        let (tx, rx) = mpsc::channel::<Frame>(4);
        let frames =
            futures_util::stream::unfold(
                rx,
                |mut rx| async move { rx.recv().await.map(|v| (v, rx)) },
            );
        let started = VideoSignal::Started {
            sid: Arc::from(sid),
            source,
            muted: false,
            frames: Box::pin(frames),
        };
        (RoomSignal::Video(started), tx)
    }

    fn white() -> Frame {
        let mut buffer = I420Buffer::new(640, 384);
        let (y, u, v) = buffer.data_mut();
        y.fill(235);
        u.fill(128);
        v.fill(128);
        VideoFrame::new(VideoRotation::VideoRotation0, Box::new(buffer))
    }

    async fn until(view: &owncord_voice_api::VideoView, state: VideoState) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while view.state() != state {
                view.changed().await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("not {state:?} but {:?}", view.state()));
    }

    /// Everyone else in the call sends only what all announce, so the list
    /// is the one the room side found, not a fixed one.
    #[tokio::test(start_paused = true)]
    async fn the_formats_this_client_can_show_are_announced() {
        let mut h = Harness::new();
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        let announce = loop {
            let (text, kind) = h.next(a).await;
            if text == "announce" {
                break announce_of(ME, &kind);
            }
        };
        assert_eq!(announce.video_decode, ["vp8", "vp9"].map(Arc::from));
    }

    #[tokio::test(start_paused = true)]
    async fn the_room_is_asked_for_what_the_open_views_show() {
        let mut h = Harness::new();
        let a = owner(1);
        let views = h.engine.video();
        let tile = views.open(a.session_id, camera(5));
        tile.show(Some(TILE));
        // Another server's call: not this room's.
        let other = views.open(SessionId::new(9).unwrap(), camera(6));
        h.start(a, KeyRole::Holder);
        h.outputs(a).await;
        assert_eq!(asked(&h.script), [(1, vec![(camera(5), Some(TILE))])]);
        let second = views.open(a.session_id, camera(6));
        h.settle().await;
        assert_eq!(
            asked(&h.script)[1..],
            [(1, vec![(camera(5), Some(TILE)), (camera(6), None)])]
        );
        // A closed view ends its stream a moment later.
        drop((tile, other));
        h.settle().await;
        assert_eq!(asked(&h.script).len(), 2);
        tokio::time::sleep(LESS_AFTER).await;
        h.settle().await;
        assert_eq!(asked(&h.script)[2..], [(1, vec![(camera(6), None)])]);
        drop(second);
    }

    /// The call loses its room: the views wait, and the new room is asked
    /// for the same sources again.
    #[tokio::test(start_paused = true)]
    async fn a_rejoined_room_is_asked_again() {
        let mut h = Harness::new();
        let a = owner(1);
        let tile = h.engine.video().open(a.session_id, camera(5));
        tile.show(Some(TILE));
        h.script.refused_video.lock().unwrap().push(camera(5));
        h.start(a, KeyRole::Holder);
        h.outputs(a).await;
        assert_eq!(tile.state(), VideoState::Refused);
        h.script.refused_video.lock().unwrap().clear();
        h.script.signal(1, RoomSignal::Lost).await;
        h.settle().await;
        assert_eq!(tile.state(), VideoState::Waiting);
        tokio::time::sleep(rejoin_delay(1)).await;
        h.settle().await;
        let want = vec![(camera(5), Some(TILE))];
        assert_eq!(asked(&h.script), [(1, want.clone()), (2, want)]);
        assert_eq!(tile.state(), VideoState::Waiting);
    }

    #[tokio::test]
    async fn a_received_track_reaches_its_view_until_it_ends() {
        let mut h = Harness::new();
        let a = owner(1);
        let tile = h.engine.video().open(a.session_id, camera(5));
        tile.show(Some(TILE));
        h.start(a, KeyRole::Holder);
        h.outputs(a).await;
        let (started, frames) = track("TR_a", camera(5));
        h.script.signal(1, started).await;
        frames.send(white()).await.unwrap();
        until(&tile, VideoState::Showing).await;
        let picture = tile.take().unwrap();
        assert_eq!((picture.size, picture.bgra[0]), (TILE, 255));

        // Published again (a camera change): the new track takes over, and
        // the end of the old one changes nothing.
        let (started, again) = track("TR_b", camera(5));
        h.script.signal(1, started).await;
        until(&tile, VideoState::Waiting).await;
        h.script
            .signal(
                1,
                RoomSignal::Video(VideoSignal::Ended { sid: "TR_a".into() }),
            )
            .await;
        again.send(white()).await.unwrap();
        until(&tile, VideoState::Showing).await;
        assert!(frames.is_closed(), "the old track is no longer read");

        // Switched off and on by its sender.
        let muted = |muted| {
            let sid = "TR_b".into();
            RoomSignal::Video(VideoSignal::Muted { sid, muted })
        };
        h.script.signal(1, muted(true)).await;
        until(&tile, VideoState::Waiting).await;
        h.script.signal(1, muted(false)).await;
        h.settle().await;
        again.send(white()).await.unwrap();
        until(&tile, VideoState::Showing).await;

        h.submit(VoiceDirective::Disconnect {
            owner: a,
            reason: DisconnectReason::UserLeft,
        });
        until(&tile, VideoState::Waiting).await;
        assert!(tile.take().is_none());
        h.engine.close().await;
    }
}
