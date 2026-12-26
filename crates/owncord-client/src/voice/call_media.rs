//! What the engine last said about the held call.

use std::collections::BTreeMap;
use std::sync::Arc;

use owncord_proto::UserId;
use owncord_proto::payloads::{VoiceQuality, VoiceWatching};
use owncord_voice_api::{
    CameraState, DeviceKind, DeviceStatus, EngineState, PeerSecurity, ScreenShareState,
    ScreenSource, ShareRights, SharedSound, SoundShareState, SoundSource, Traffic, VoiceError,
    VoiceOutputKind,
};

/// What the engine last reported for the held call (the voice panel,
/// UI-11).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CallMedia {
    /// The engine's latest state; `None` until it reports one.
    pub state: Option<EngineState>,
    /// The failure that ended the media, if any: a room that could not be
    /// joined or kept ([`VoiceError::Connect`]), end-to-end encryption
    /// ([`VoiceError::E2ee`], [`VoiceError::HolderRefused`]) or the call held elsewhere. Cleared when the
    /// engine connects again.
    pub error: Option<VoiceError>,
    /// The engine was connected in this call at least once.
    pub was_connected: bool,
    /// Round trip to the media server, from the engine's statistics.
    pub rtt_ms: Option<u32>,
    /// How often the engine's statistics said that sound from someone else
    /// arrived, in this room (the connection test waits for one more).
    pub heard: u32,
    /// The same for a camera or a screen.
    pub seen: u32,
    /// Recent audio packet loss in per mille, measured with it.
    pub loss_permille: u16,
    /// Worst jitter of the audio streams in ms, measured with it.
    pub jitter_ms: u16,
    /// What goes to the media server, measured with it.
    pub sent: Traffic,
    /// What comes from the media server, measured with it.
    pub received: Traffic,
    /// How many statistics this connection to the room gave; 0 before the
    /// first, when the numbers above mean nothing.
    pub measured: u32,
    /// The sound the server set for the channel: the bit rate in bit/s and
    /// its name for it.
    pub sound: Option<(u32, VoiceQuality)>,
    /// Everyone who speaks now, this user included, by user id; nobody
    /// while the call is not connected.
    pub speaking: Arc<[UserId]>,
    /// This user is among them.
    pub own_speaking: bool,
    /// The media server takes no microphone from this user now: they can
    /// only listen.
    pub listen_only: bool,
    /// No microphone of this computer works.
    pub no_microphone: bool,
    /// The microphone could not be sent to the call, and is tried again.
    pub mic_not_sent: bool,
    /// What else the media server takes from this user now.
    pub rights: ShareRights,
    /// How far everyone else's identity is trusted, once their announce was
    /// checked in this call.
    pub peers: Arc<BTreeMap<UserId, PeerSecurity>>,
    /// Everyone who speaks and whose sound arrives but does not decrypt.
    pub not_decrypted: Arc<[UserId]>,
    /// Whose key the call waits for before it can start, once they do not
    /// answer.
    pub waits_for: Option<UserId>,
    /// The safety number the others see for this user.
    pub own_safety: Option<Arc<str>>,
    /// This user's camera.
    pub camera: CameraState,
    /// This user's shared screen.
    pub screen: ScreenShareState,
    /// The sound of this user's shared screen.
    pub share_sound: SoundShareState,
    /// The screen or window this user picked last does not work, and the one
    /// before it is still shared: both, until they share something anew.
    pub share_kept: Option<(ScreenSource, ScreenSource)>,
    /// The music this user shares.
    pub music: SoundShareState,
    /// The music and screen sounds the others share, in order.
    pub shared_sounds: Arc<[SoundSource]>,
    /// Whose screens and music the others watch and hear, by who does.
    pub watching: Arc<[VoiceWatching]>,
}

impl CallMedia {
    pub(super) fn note(&mut self, kind: &VoiceOutputKind, me: Option<UserId>) {
        match kind {
            VoiceOutputKind::State(state) => {
                if matches!(state, EngineState::Connected { .. }) {
                    self.was_connected = true;
                    self.error = None;
                } else {
                    // These were about the room that is gone.
                    self.speaking = Arc::default();
                    self.own_speaking = false;
                    self.not_decrypted = Arc::default();
                    self.rtt_ms = None;
                    (self.heard, self.seen) = (0, 0);
                    self.loss_permille = 0;
                    self.jitter_ms = 0;
                    (self.sent, self.received) = Default::default();
                    self.measured = 0;
                }
                self.state = Some(state.clone());
            }
            VoiceOutputKind::Stats(stats) => {
                self.rtt_ms = stats.rtt_ms;
                self.heard = self.heard.saturating_add(u32::from(stats.audio_heard));
                self.seen = self.seen.saturating_add(u32::from(stats.video_seen));
                self.loss_permille = stats.packet_loss_permille;
                self.jitter_ms = stats.jitter_ms;
                (self.sent, self.received) = (stats.sent, stats.received);
                self.measured = self.measured.saturating_add(1);
            }
            VoiceOutputKind::Error(
                e @ (VoiceError::Connect
                | VoiceError::E2ee(_)
                | VoiceError::HolderRefused(_)
                | VoiceError::HeldElsewhere),
            ) => self.error = Some(e.clone()),
            VoiceOutputKind::Speaking(users)
                if matches!(self.state, Some(EngineState::Connected { .. })) =>
            {
                self.speaking = users.clone();
                self.own_speaking = me.is_some_and(|me| users.contains(&me));
            }
            VoiceOutputKind::ListenOnly(on) => self.listen_only = *on,
            VoiceOutputKind::MicrophoneNotSent(on) => self.mic_not_sent = *on,
            VoiceOutputKind::Device(report) if report.kind == DeviceKind::AudioInput => {
                self.no_microphone = !matches!(
                    report.status,
                    DeviceStatus::Working | DeviceStatus::Switched
                );
            }
            VoiceOutputKind::ShareRights(rights) => self.rights = *rights,
            VoiceOutputKind::Peer(peer) => {
                Arc::make_mut(&mut self.peers).insert(peer.user, peer.clone());
            }
            VoiceOutputKind::NotDecrypted(users)
                if matches!(self.state, Some(EngineState::Connected { .. })) =>
            {
                self.not_decrypted = users.clone();
            }
            VoiceOutputKind::WaitsFor(user) => self.waits_for = *user,
            VoiceOutputKind::PeerGone(user) => self.peer_left(*user),
            VoiceOutputKind::Camera(state) => self.camera = *state,
            VoiceOutputKind::ScreenShare(state) => self.screen = *state,
            VoiceOutputKind::SoundShare(SharedSound::Stream, state) => self.share_sound = *state,
            VoiceOutputKind::SoundShare(SharedSound::Music, state) => self.music = *state,
            VoiceOutputKind::SharedSounds(sounds) => self.shared_sounds = sounds.clone(),
            _ => {}
        }
    }

    /// `user` left: what was known about their key goes.
    pub(super) fn peer_left(&mut self, user: UserId) {
        if self.peers.contains_key(&user) {
            Arc::make_mut(&mut self.peers).remove(&user);
        }
    }
}
