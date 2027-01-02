//! The engine task: one call at a time, one room per join attempt.

mod call;
mod camera;
mod encryption;
mod failure;
mod heard_sounds;
mod local_screen;
mod microphone;
mod publish_video;
mod remote_audio;
mod remote_video;
mod rooms;
mod share_screen;
mod share_sound;
mod speaking;
mod stats;
mod stream_info;
mod timers;
mod unheard;

pub(super) use call::LiveRoom;
#[cfg(test)]
pub(super) use camera::OPEN_LIMIT;
#[cfg(test)]
pub(super) use failure::FAILURE_PAUSE;
pub(super) use microphone::MAX_PUBLISH_TRIES;
#[cfg(test)]
pub(super) use rooms::{MAX_JOIN_TRIES, REJOIN_FOR, RESTORE_WAIT, STABLE_AFTER, rejoin_delay};
#[cfg(test)]
pub(super) use stats::STATS_EVERY;
#[cfg(test)]
pub(super) use stream_info::READ_EVERY;

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use futures_util::FutureExt as _;
use owncord_crypto::KeySlot;
use owncord_voice_api::{
    CallSecurity, DeviceSelection, DisconnectReason, EngineState, KeyRole, MicPreview, ShareRights,
    VideoStage, VoiceDirective, VoiceError, VoiceOutput, VoiceOutputKind, VoiceOutputSender,
    VoiceOwner, VoiceToken,
};
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use self::call::{Call, Done, Live, Media, Place};
use self::camera::{CallCamera, LocalCamera};
use self::heard_sounds::CallSounds;
use self::local_screen::LocalScreen;
use self::microphone::Mic;
use self::publish_video::CallVideo;
use self::remote_audio::LiveAudio;
use self::share_screen::CallScreen;
use self::share_sound::{CallShares, Sounds};
use self::stats::LiveStats;
use self::stream_info::StreamInfos;
use super::own_speaking::RingAnnouncer;
use super::speakers::Speakers;
use super::video::Video;
use super::{Devices, SessionServers};
use crate::audio::{AudioEvent, AudioIo, Sound};
use crate::e2ee::{E2eeMachine, Input};
use crate::room::{RoomConnector, RoomSignal, signal_url};

/// Wait before the n-th retry of a first join or a publish (n from 1):
/// 1 s, 2 s, 4 s.
pub(crate) fn retry_delay(n: u32) -> Duration {
    Duration::from_secs(1 << n.saturating_sub(1).min(4))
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
    infos: StreamInfos,
    camera: LocalCamera,
    screen: LocalScreen,
    sounds: Sounds,
    /// Remote track readers (see [`remote_audio::read_track`]), video ones
    /// too; aborted when their track ends or their room is left.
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
            infos: StreamInfos::default(),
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
            self.read_streams();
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
                rejoin,
            } => {
                let how = (initial_role, rejoin);
                self.connect(owner, &url, token, how, &devices, &security)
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
            VoiceDirective::SetVideoRules { owner, rules } => {
                if let Some(call) = self.call.as_mut().filter(|c| c.owner == owner) {
                    call.set_video_rules(rules);
                }
            }
            VoiceDirective::SetVideo(settings) => self.camera.settings = settings,
            VoiceDirective::SetDevices(devices) => self.select(&devices),
            VoiceDirective::SetProcessing(p) => self.audio.set_processing(&p),
            VoiceDirective::PreviewMicrophone(what) => self.audio.preview_microphone(what),
            VoiceDirective::RetryMicrophone => self.audio.retry_microphone(),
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
        (role, rejoin): (KeyRole, bool),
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
            was_live: rejoin,
            lost_at: None,
            listen_only: false,
            rights: ShareRights::default(),
            video: CallVideo::new(security.me, encoders),
            camera: CallCamera::default(),
            screen: CallScreen::default(),
            sounds: CallSounds::default(),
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
            mic_not_sent: false,
            devices_down: Vec::new(),
        });
        self.calls += 1;
        self.audio.start_call(self.calls);
        self.audio.set_muted(true);
        self.audio.set_deafened(true);
        self.feed(Input::JoinStarted { role }).await;
    }

    // ── Shutdown ────────────────────────────────────────────────────────────

    /// Ends the call (a running join is cancelled, the room closed) and
    /// joins every join and close still running, side by side; a room that
    /// finishes joining now is closed at once. No outputs: nothing reads
    /// them any more.
    async fn shutdown(&mut self) {
        self.end();
        self.audio.preview_microphone(MicPreview::Off);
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
