//! The scripted room, the fake devices and [`Harness`], which drives the
//! engine through them.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Log {
    Join {
        room: u64,
        url: String,
        token: String,
        keys: Vec<(KeySlot, Vec<u8>)>,
        send: KeySlot,
        rejoin: bool,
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
    /// Whether the room was told to repair lost video packets.
    RepairVideo {
        room: u64,
        on: bool,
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
    Preview(owncord_voice_api::MicPreview),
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
pub(super) enum Plan {
    Join,
    Fail,
    /// Waits for the test: `true` joins, `false` fails; a cancel ends it.
    Hold(oneshot::Receiver<bool>),
    /// Like `Hold`, but finishes even when cancelled (a join that completes
    /// in the same instant it is given up).
    Stubborn(oneshot::Receiver<bool>),
}

#[derive(Default)]
pub(super) struct Script {
    log: Mutex<Vec<Log>>,
    /// How long the graphics driver takes to say what it decodes, and as
    /// long again what it encodes.
    pub(super) slow_driver: Mutex<Option<Duration>>,
    /// Added to every wait before a rejoin.
    pub(super) spread: Mutex<Duration>,
    pub(super) not_ready: AtomicBool,
    pub(super) refuse_keys: AtomicBool,
    /// The SDK panics when it gets a key.
    pub(super) keys_panic: AtomicBool,
    rooms: AtomicU64,
    plans: Mutex<VecDeque<Plan>>,
    closes: Mutex<VecDeque<oneshot::Receiver<()>>>,
    publishes: Mutex<VecDeque<oneshot::Receiver<bool>>>,
    events: Mutex<HashMap<u64, mpsc::Sender<RoomSignal>>>,
    /// The bit rate each publish asked for.
    pub(super) bitrates: Mutex<Vec<Option<u32>>>,
    /// The rooms the user joins take no microphone from them.
    pub(super) mic_refused: AtomicBool,
    /// The published microphone's publication is gone from its room.
    pub(super) mic_gone: AtomicBool,
    /// The rooms the user joins take no camera from them.
    camera_refused: AtomicBool,
    pub(super) screen_refused: AtomicBool,
    /// How the next publishes of the camera end, after the test's word.
    video_publishes: Mutex<VecDeque<oneshot::Receiver<bool>>>,
    /// The published camera's publication is gone from its room.
    pub(super) video_gone: AtomicBool,
    /// The next change of a video fails.
    pub(super) video_stuck: AtomicBool,
    /// The rooms the user joins take no shared sound from them.
    sounds_refused: AtomicBool,
    /// How the next publishes of a shared sound end, after the test's word.
    pub(super) sound_publishes: Mutex<VecDeque<oneshot::Receiver<bool>>>,
    /// The publications of shared sounds are gone from their room.
    pub(super) sounds_gone: AtomicBool,
    /// The left samples each room's shared sounds got.
    pub(super) heard: Mutex<Vec<(u64, SharedSound, i16)>>,
    /// The pictures each room's camera track got.
    pub(super) pictures: Mutex<HashMap<u64, usize>>,
    /// The ready-made pictures each room's screen got: whether each was a
    /// keyframe.
    pub(super) ready: Mutex<Vec<(u64, bool)>>,
    /// It takes no more of them for now.
    pub(super) ready_refused: AtomicBool,
    /// What the call asks of who makes them; an ask for a keyframe once.
    pub(super) asks: Mutex<Asks>,
    pub(super) encoders: Mutex<Encoders>,
    /// The sources a room refuses to receive.
    pub(super) refused_video: Mutex<Vec<VideoSource>>,
    /// What the next readings of a room's counters answer.
    pub(super) counters: Mutex<VecDeque<RoomCounters>>,
    /// What each reading of a camera or screen answers, and how often one was
    /// read.
    pub(super) streams: Mutex<HashMap<VideoSource, StreamCounters>>,
    /// The same of this client's own.
    pub(super) own_stream: Mutex<Option<StreamCounters>>,
    pub(super) stream_reads: AtomicU64,
}

impl Script {
    fn driver_answers(&self) -> impl Future<Output = ()> + Send + 'static {
        let slow = *self.slow_driver.lock().unwrap();
        async move {
            if let Some(slow) = slow {
                tokio::time::sleep(slow).await;
            }
        }
    }

    pub(super) fn log(&self) -> Vec<Log> {
        self.log.lock().unwrap().clone()
    }

    fn push(&self, entry: Log) {
        self.log.lock().unwrap().push(entry);
    }

    pub(super) fn plan(&self, plan: Plan) {
        self.plans.lock().unwrap().push_back(plan);
    }

    pub(super) fn hold(&self) -> oneshot::Sender<bool> {
        let (tx, rx) = oneshot::channel();
        self.plan(Plan::Hold(rx));
        tx
    }

    pub(super) fn stubborn(&self) -> oneshot::Sender<bool> {
        let (tx, rx) = oneshot::channel();
        self.plan(Plan::Stubborn(rx));
        tx
    }

    /// The next publish waits for the test: `true` publishes.
    pub(super) fn hold_publish(&self) -> oneshot::Sender<bool> {
        let (tx, rx) = oneshot::channel();
        self.publishes.lock().unwrap().push_back(rx);
        tx
    }

    /// The next publish of the camera waits for the test.
    pub(super) fn hold_video(&self) -> oneshot::Sender<bool> {
        let (tx, rx) = oneshot::channel();
        self.video_publishes.lock().unwrap().push_back(rx);
        tx
    }

    pub(super) fn hold_close(&self) -> oneshot::Sender<()> {
        let (tx, rx) = oneshot::channel();
        self.closes.lock().unwrap().push_back(rx);
        tx
    }

    pub(super) fn joins(&self) -> Vec<u64> {
        self.log()
            .iter()
            .filter_map(|l| match l {
                Log::Join { room, .. } => Some(*room),
                _ => None,
            })
            .collect()
    }

    pub(super) async fn signal(&self, room: u64, signal: RoomSignal) {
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

    fn spread(&self, _: Duration) -> Duration {
        *self.0.spread.lock().unwrap()
    }

    fn video_formats(&self) -> BoxFuture<Vec<Arc<str>>> {
        let answer = self.0.driver_answers();
        Box::pin(async move {
            answer.await;
            vec!["vp8".into(), "vp9".into()]
        })
    }

    fn encoders(&self) -> BoxFuture<Encoders> {
        let encoders = *self.0.encoders.lock().unwrap();
        let answer = self.0.driver_answers();
        Box::pin(async move {
            answer.await;
            encoders
        })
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
            rejoin: request.rejoin,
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
        assert!(
            !self.script.keys_panic.load(Ordering::SeqCst),
            "sdk failure"
        );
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
            let sink = Arc::new(FakeSink {
                room,
                script: script.clone(),
            });
            Ok(Box::new(FakeVideo { room, script, sink }) as Box<dyn LocalVideo>)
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

    fn repair_video(&self, on: bool) {
        let room = self.room;
        self.script.push(Log::RepairVideo { room, on });
    }

    fn receive_sounds(&self, wanted: WantedSounds) {
        let room = self.room;
        self.script.push(Log::Sounds { room, wanted });
    }

    fn counters(&self) -> BoxFuture<Option<RoomCounters>> {
        let next = self.script.counters.lock().unwrap().pop_front();
        Box::pin(async move { next })
    }

    fn video_counters(&self, source: VideoSource) -> BoxFuture<Option<StreamCounters>> {
        self.script.stream_reads.fetch_add(1, Ordering::SeqCst);
        let now = self.script.streams.lock().unwrap().get(&source).cloned();
        Box::pin(async move { now })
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

struct FakeVideo {
    room: u64,
    script: Arc<Script>,
    sink: Arc<FakeSink>,
}

struct FakeSink {
    room: u64,
    script: Arc<Script>,
}

impl LocalVideo for FakeVideo {
    fn sink(&self) -> Arc<dyn PictureSink> {
        self.sink.clone()
    }

    fn follow(&self, spec: &VideoSpec) -> bool {
        let (room, spec) = (self.room, *spec);
        self.script.push(Log::ChangeVideo { room, spec });
        !self.script.video_stuck.swap(false, Ordering::SeqCst)
    }

    fn counters(&self) -> BoxFuture<Option<StreamCounters>> {
        self.script.stream_reads.fetch_add(1, Ordering::SeqCst);
        let now = self.script.own_stream.lock().unwrap().clone();
        Box::pin(async move { now })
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

impl PictureSink for FakeSink {
    fn ready(&self, picture: &Encoded) -> bool {
        let taken = !self.script.ready_refused.load(Ordering::SeqCst);
        if taken {
            let mut ready = self.script.ready.lock().unwrap();
            ready.push((self.room, picture.key));
        }
        taken
    }

    fn asks(&self) -> Asks {
        let mut asks = self.script.asks.lock().unwrap();
        let now = *asks;
        asks.keyframe = false;
        now
    }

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

pub(super) fn mic_right(allowed: bool) -> RoomSignal {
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
pub(super) struct FakeAudio {
    script: Arc<Script>,
    control: Mutex<crate::audio::MixerControl>,
    mixer: crate::audio::SharedMixer,
    events: Mutex<Option<mpsc::Receiver<AudioEvent>>>,
    pub(super) events_tx: mpsc::Sender<AudioEvent>,
    /// How often the engine asked whether it may capture (once per
    /// publish check): a measure of how often its timer fires.
    pub(super) asked: AtomicU64,
    /// How often the microphone was opened.
    pub(super) mic_opens: AtomicU64,
}

impl std::fmt::Debug for FakeAudio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FakeAudio")
    }
}

impl FakeAudio {
    pub(super) fn new(script: Arc<Script>) -> Arc<Self> {
        let (mixer, control, _) = crate::audio::new_mixer();
        let (events_tx, events) = mpsc::channel(16);
        Arc::new(Self {
            script,
            control: Mutex::new(control),
            mixer,
            events: Mutex::new(Some(events)),
            events_tx,
            asked: AtomicU64::new(0),
            mic_opens: AtomicU64::new(0),
        })
    }

    /// One 10 ms mono pull of the mixer, as the output device would.
    pub(super) fn play(&self) -> Vec<f32> {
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
    fn mic_opens(&self) -> u64 {
        self.mic_opens.load(Ordering::SeqCst)
    }
    fn set_processing(&self, processing: &owncord_voice_api::AudioProcessing) {
        self.script
            .push(Log::Processing(processing.input_volume.percent()));
    }
    fn preview_microphone(&self, what: owncord_voice_api::MicPreview) {
        self.script.push(Log::Preview(what));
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
pub(super) fn remote_track(sid: &str, user: i64) -> (RoomSignal, mpsc::Sender<Vec<i16>>) {
    remote_sound(sid, user, Sound::Voice)
}

pub(super) fn remote_sound(
    sid: &str,
    user: i64,
    sound: Sound,
) -> (RoomSignal, mpsc::Sender<Vec<i16>>) {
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

pub(super) fn uid(id: i64) -> UserId {
    UserId::new(id).unwrap()
}

pub(super) const ME: i64 = 2;

pub(super) fn capped_at(cap: u64) -> VideoRules {
    VideoRules { cap, repair: false }
}

pub(super) fn owner(attempt: u64) -> VoiceOwner {
    VoiceOwner {
        session_id: SessionId::new(1).unwrap(),
        channel: ChannelId::new(10).unwrap(),
        join_attempt: JoinAttempt(attempt),
        request_id: RequestId::from_random_bytes([attempt as u8; 16]),
    }
}

pub(super) fn connect(owner: VoiceOwner, role: KeyRole) -> VoiceDirective {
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
        rejoin: false,
    }
}

pub(super) fn signal(owner: VoiceOwner, event: VoiceInboundEvent) -> VoiceDirective {
    VoiceDirective::Signal { owner, event }
}

pub(super) fn participant(user: i64) -> VoiceParticipant {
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

pub(super) struct Harness {
    pub(super) engine: Arc<LiveKitEngine>,
    out: VoiceOutputReceiver,
    /// Outputs read but not asked for yet.
    kept: VecDeque<VoiceOutput>,
    pub(super) script: Arc<Script>,
    pub(super) cameras: FakeCameras,
    pub(super) screens: FakeScreens,
    pub(super) apps: FakeApps,
}

impl Harness {
    pub(super) fn new() -> Self {
        Self::with_audio(Arc::new(NoAudio))
    }

    pub(super) fn with_audio(audio: Arc<dyn AudioIo>) -> Self {
        Self::with_script(Arc::new(Script::default()), audio)
    }

    pub(super) fn with_script(script: Arc<Script>, audio: Arc<dyn AudioIo>) -> Self {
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

    pub(super) fn submit(&self, d: VoiceDirective) {
        self.engine.submit(d).unwrap();
    }

    /// Starts `owner`'s call as the client does: the `Connect`, then the
    /// user's controls (unmuted, undeafened); a call starts muted and
    /// deafened in the engine until told otherwise.
    pub(super) fn start(&self, owner: VoiceOwner, role: KeyRole) {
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
    pub(super) async fn settle(&self) {
        for _ in 0..64 {
            tokio::task::yield_now().await;
        }
    }

    /// Every output so far for `owner`, as short text.
    pub(super) async fn outputs(&mut self, owner: VoiceOwner) -> Vec<String> {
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
    pub(super) async fn next(&mut self, owner: VoiceOwner) -> (String, VoiceOutputKind) {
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

pub(super) fn announce_of(user: i64, kind: &VoiceOutputKind) -> PeerAnnounce {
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
pub(super) struct Holder {
    m: E2eeMachine,
    frames: Vec<OutboundSignal>,
    pub(super) key: Vec<u8>,
}

impl Holder {
    pub(super) fn new() -> Self {
        Self::at(1)
    }

    pub(super) fn at(user: i64) -> Self {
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

    pub(super) fn handle(&mut self, input: Input) {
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

    pub(super) fn announce(&self) -> PeerAnnounce {
        let a = self
            .frames
            .iter()
            .find(|f| matches!(f, OutboundSignal::Announce { .. }))
            .unwrap();
        as_peer_announce(1, a)
    }

    /// Offers made since the last call, as the member receives them.
    pub(super) fn take_offers(&mut self) -> Vec<PeerOffer> {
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
