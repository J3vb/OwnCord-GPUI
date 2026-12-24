//! Value types of the voice interface (section 9.2).

use owncord_proto::{ChannelId, RequestId, SessionId, UserId};
use secrecy::{ExposeSecret, SecretSlice, SecretString};
use std::fmt;
use std::sync::Arc;

use crate::rights::ShareRights;
use crate::video::PictureSize;

/// One voice join within a session. Bumped on every join and every leave, so
/// a late event for an earlier join (a `voice_moved` queued before a leave)
/// cannot act on the current call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JoinAttempt(pub u64);

impl JoinAttempt {
    /// The next attempt (saturating: 2^64 joins never happen).
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// Who a call belongs to. Every directive and output names it; the router
/// drops anything whose owner is not the current one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VoiceOwner {
    /// The sign-in that holds the call.
    pub session_id: SessionId,
    /// The voice channel.
    pub channel: ChannelId,
    /// The join within that session.
    pub join_attempt: JoinAttempt,
    /// The `voice_join` request the token answered.
    pub request_id: RequestId,
}

/// Where the account's one call is (section 9.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CallOwnership {
    /// No call on this account that this client knows of.
    #[default]
    None,
    /// This client holds the call.
    HeldHere(VoiceOwner),
    /// Another device of the account holds a call in `channel`: the UI shows
    /// "in a call on another device" with a "move call here" action; this
    /// client never sends `voice_leave` for it and never rejoins on its own.
    ElsewhereOnAccount {
        /// The channel the other device is in.
        channel: ChannelId,
    },
}

/// The E2EE role this client starts with (`voice_token.is_key_holder`). Only
/// the initial role: the holder is re-derived from the roster on every join
/// and leave (section 9.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyRole {
    /// Generates and distributes the room key.
    Holder,
    /// Receives the room key from the holder.
    Member,
}

/// A LiveKit access token: a secret (KEY-3), redacted in `Debug`.
#[derive(Clone)]
pub struct VoiceToken(pub SecretString);

impl fmt::Debug for VoiceToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("VoiceToken([redacted])")
    }
}

/// This device's voice identity key (PKCS#8 DER of an ECDSA P-256 key) for
/// one `{host}:{userId}` (KEY-6): a secret, redacted in `Debug`, exposed in
/// one place only. Cloning copies the `Arc`, never the bytes. The engine
/// parses it with `owncord-crypto`; this crate never looks inside.
#[derive(Clone)]
pub struct IdentitySecret(Arc<SecretSlice<u8>>);

impl IdentitySecret {
    /// Wraps the key bytes.
    pub fn new(pkcs8: SecretSlice<u8>) -> Self {
        Self(Arc::new(pkcs8))
    }

    /// The key bytes, for parsing only.
    pub fn expose_pkcs8(&self) -> &[u8] {
        self.0.expose_secret()
    }
}

impl fmt::Debug for IdentitySecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IdentitySecret([redacted])")
    }
}

/// A peer's stored identity pins as the pin file holds them: the text form
/// of `owncord_crypto::PinSet`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinRead {
    /// Nothing stored for this peer.
    Unpinned,
    /// The stored text.
    Pinned(Arc<str>),
    /// The store cannot be read: the engine fails closed and reports the
    /// peer as [`PeerTrust::StoreFailed`] (E2E-5).
    Unavailable,
}

/// The answer to [`PinBook::write`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinWrite {
    /// Accepted into the in-memory pin set (saving to disk follows; a failed
    /// save is reported by the client on its own path, never here).
    Stored,
    /// The stored pins are no longer `expected` (the user confirmed or
    /// removed a key meanwhile): read again, recompute, retry.
    Conflict,
    /// The store refused it: the engine reports the peer as
    /// [`PeerTrust::StoreFailed`], never as verified.
    Refused,
}

/// The identity pins of one server (`<data>/identity_pins.json`, scoped to
/// the host by the client). Both calls are quick and never block on I/O:
/// the client serves reads from memory and writes behind (E2E-2). The user's
/// own changes (confirm, remove) go through the same store, so the engine
/// writes with compare-and-swap.
pub trait PinBook: fmt::Debug + Send + Sync + 'static {
    /// The pins of `user`.
    fn read(&self, user: UserId) -> PinRead;
    /// Replaces the pins of `user` with `new` if they are still `expected`
    /// (`None`: still unpinned).
    fn write(&self, user: UserId, expected: Option<Arc<str>>, new: Arc<str>) -> PinWrite;
}

/// What the engine needs to run E2EE for one call: who this client is, the
/// key it signs announces with, and where peer pins live. The client checks
/// that the key parses, matches the key sent in `auth` and that `me` is the
/// session's user before it accepts it.
#[derive(Debug, Clone)]
pub struct CallSecurity {
    /// The signed-in user (announce signatures and v3 offers bind it).
    pub me: UserId,
    /// This device's identity key.
    pub identity: IdentitySecret,
    /// This server's peer pins.
    pub pins: Arc<dyn PinBook>,
}

/// An audio or video device id as the OS backend names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeviceId(pub Arc<str>);

/// Device class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    /// Microphone.
    AudioInput,
    /// Speakers or headphones.
    AudioOutput,
    /// Camera.
    Camera,
}

/// One device the engine can use.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeviceInfo {
    /// Backend id.
    pub id: DeviceId,
    /// Display name (sanitised before display).
    pub name: Arc<str>,
    /// Class.
    pub kind: DeviceKind,
    /// The OS default for its class.
    pub is_default: bool,
}

/// Which devices to use; `None` follows the OS default.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceSelection {
    /// Microphone.
    pub input: Option<DeviceId>,
    /// Output.
    pub output: Option<DeviceId>,
    /// Camera.
    pub camera: Option<DeviceId>,
}

/// Per-peer playback volume in percent, `0..=200` (clamped).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PeerVolume(u16);

impl PeerVolume {
    /// Unity gain.
    pub const DEFAULT: Self = Self(100);

    /// A volume, clamped to `0..=200`.
    pub const fn new(percent: u16) -> Self {
        Self(if percent > 200 { 200 } else { percent })
    }

    /// The percentage.
    pub const fn percent(self) -> u16 {
        self.0
    }
}

/// A sound somebody shares in the call beside their microphone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SharedSound {
    /// The sound of their shared screen.
    Stream,
    /// The music of one of their apps.
    Music,
}

/// One user's shared sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SoundSource {
    /// Who shares it.
    pub user: UserId,
    /// Which one.
    pub sound: SharedSound,
}

/// Whose sound on this computer to share.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SoundTarget {
    /// Every app's except this one.
    Everything,
    /// The app a window belongs to.
    Window {
        /// The window, as the system names it.
        window: u64,
        /// The process that owns it.
        process: u32,
    },
    /// An app from [`crate::VoiceEngine::sound_apps`].
    App(SoundAppId),
}

/// Names an app that has the sound output open, while it runs. Only what
/// [`crate::VoiceEngine::sound_apps`] gave means anything.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SoundAppId {
    /// The system's number for it, or 0.
    pub process: u32,
    /// The system's name for it.
    pub program: Arc<str>,
}

/// An app whose sound can be shared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundApp {
    /// What names it.
    pub id: SoundAppId,
    /// Its name, as the app gave it (not sanitised).
    pub name: Arc<str>,
    /// Its icon, where the system has one.
    pub icon: Option<AppIcon>,
    /// It plays now.
    pub playing: bool,
}

/// An app's icon, 4 bytes a pixel: red, green, blue, alpha.
#[derive(Clone, PartialEq, Eq)]
pub struct AppIcon {
    /// Pixels from left to right.
    pub width: u32,
    /// Pixels from top to bottom.
    pub height: u32,
    /// The rows from top to bottom.
    pub rgba: Arc<[u8]>,
}

impl fmt::Debug for AppIcon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AppIcon({}x{})", self.width, self.height)
    }
}

/// What one shared sound of this client does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum SoundShareState {
    /// Not shared.
    #[default]
    Off,
    /// Asked for, not sent yet (or again: the call reconnects).
    Starting,
    /// Others can hear it.
    On,
}

/// Why a shared sound of this client stopped by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SoundShareProblem {
    /// The media server takes no such track from this user.
    NotAllowed,
    /// This system cannot give one app's sound.
    Unsupported,
    /// The app is not there (any more).
    AppGone,
    /// The sound could not be captured.
    Failed,
    /// It could not be sent.
    NotSent,
}

/// A screen or window of this computer, while it exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ScreenSource {
    /// A whole screen.
    Screen {
        /// The screen, as the system names it.
        monitor: u64,
    },
    /// One window.
    Window {
        /// The window, as the system names it.
        window: u64,
        /// The process that owns it.
        process: u32,
    },
    /// What the user picks in the desktop's own dialog, which opens when the
    /// share starts: some desktops let no app list screens and windows.
    Desktop {
        /// Another number is another question.
        ask: u32,
    },
}

/// A small picture of a screen or window, for the user to pick from.
#[derive(Clone, PartialEq, Eq)]
pub struct ScreenPreview {
    /// Its size.
    pub size: PictureSize,
    /// Blue, green, red and 255 for each pixel, without gaps.
    pub bgra: Vec<u8>,
}

impl fmt::Debug for ScreenPreview {
    /// Without what is on the screen.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScreenPreview")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// A screen or window that can be shared.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ShareableScreen {
    /// Names it in a [`ScreenShare`].
    pub source: ScreenSource,
    /// The window's title, as its app gave it; empty for a screen.
    pub title: Arc<str>,
    /// The number the system shows for a screen; 0 for a window.
    pub number: u32,
    /// Its size now.
    pub size: PictureSize,
    /// Pictures a second a screen shows, when known.
    pub refresh: Option<u32>,
}

impl fmt::Debug for ShareableScreen {
    /// Without the title, which can say what the user reads.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShareableScreen")
            .field("source", &self.source)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// What matters most in a shared screen when the connection is short.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ShareMode {
    /// Sharp text: pictures are left out before they are made smaller.
    #[default]
    Detail,
    /// Smooth games and films: the picture gets smaller first.
    Motion,
}

/// How large a shared screen is sent. It is never made larger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShareQuality {
    /// 720p at a low rate.
    Low,
    /// 720p.
    Medium,
    /// 1080p.
    High,
    /// As large as the screen or window is.
    Source,
}

/// A screen to share, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScreenShare {
    /// What to share.
    pub source: ScreenSource,
    /// How large.
    pub quality: ShareQuality,
    /// What matters most.
    pub mode: ShareMode,
    /// The most pictures a second.
    pub fps: u32,
    /// The mouse pointer is seen too.
    pub cursor: bool,
    /// A smaller copy goes out beside it, for who has a slow connection.
    pub copy: bool,
}

/// This client's shared screen in a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ScreenShareState {
    /// Nothing is shared.
    #[default]
    Off,
    /// Asked for; nobody gets it yet (the capture starts, or the call has no
    /// media connection).
    Starting,
    /// The window shows nothing, as a minimised one does, so the others see
    /// nothing of it: it waits for the user to open it.
    NoPicture,
    /// It is sent.
    On,
}

/// Why this client's shared screen stopped by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ScreenShareProblem {
    /// The media server takes no screen from this user now.
    NotAllowed,
    /// This system cannot capture its screen.
    Unsupported,
    /// The window was closed or the screen unplugged.
    Gone,
    /// The user picked nothing in the desktop's dialog.
    Declined,
    /// It could not be captured for another reason.
    Failed,
    /// It was sent, and then its capture broke for good.
    Stopped,
    /// It could not be sent to the call.
    NotSent,
}

/// How loud the microphone must be before it is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sensitivity {
    /// The engine follows the room's noise and the user's voice.
    Auto,
    /// A fixed level on the settings slider, `0..=100`: 0 lets only loud
    /// speech through, 100 sends everything (no gate).
    Manual(u8),
}

/// What happens to the user's own sound before it is sent, and how loud the
/// call plays. One set for every call; a change applies to a running one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioProcessing {
    /// Take what the speakers play out of the microphone.
    pub echo_cancellation: bool,
    /// Filter out steady background noise.
    pub noise_suppression: bool,
    /// Filter out keyboards, pets and other sounds that are not a voice, on
    /// top of [`Self::noise_suppression`] (without which it does nothing).
    pub enhanced_suppression: bool,
    /// Keep the voice at an even level.
    pub auto_gain: bool,
    /// The microphone's volume.
    pub input_volume: PeerVolume,
    /// The volume of everything the call plays, on top of each peer's own.
    pub output_volume: PeerVolume,
    /// When the microphone opens.
    pub sensitivity: Sensitivity,
}

impl Default for AudioProcessing {
    fn default() -> Self {
        Self {
            echo_cancellation: true,
            noise_suppression: true,
            enhanced_suppression: false,
            auto_gain: true,
            input_volume: PeerVolume::DEFAULT,
            output_volume: PeerVolume::DEFAULT,
            sensitivity: Sensitivity::Auto,
        }
    }
}

/// How large and how often this client's camera is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CameraQuality {
    /// 360p, 15 pictures a second.
    Low,
    /// 720p, 30 pictures a second.
    #[default]
    Medium,
    /// 1080p, 30 pictures a second.
    High,
    /// What the camera gives, up to 4K, 30 pictures a second.
    Source,
}

/// A video format to send in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VideoFormat {
    /// VP8: every client shows it.
    Vp8,
    /// H.264.
    H264,
    /// VP9.
    Vp9,
}

impl VideoFormat {
    /// Its name in a `video_decode` list.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Vp8 => "vp8",
            Self::H264 => "h264",
            Self::Vp9 => "vp9",
        }
    }
}

/// How this client's video is sent. One set for every call; a change applies
/// to a running one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VideoSettings {
    /// The camera's.
    pub camera: CameraQuality,
    /// The format to send in; `None` lets the engine choose. While someone in
    /// the call cannot show it, VP8 is sent.
    pub format: Option<VideoFormat>,
}

/// This client's camera in a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CameraState {
    /// Off.
    #[default]
    Off,
    /// Turned on; nobody gets it yet (it opens, or the call has no media
    /// connection).
    Starting,
    /// It is sent.
    On,
}

/// Why the camera is off although it was turned on, or shows no preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CameraProblem {
    /// No camera is connected.
    NoCamera,
    /// The OS or its privacy settings keep the app from it.
    Denied,
    /// Another app uses it.
    Busy,
    /// Parts of the system it needs are not installed.
    Unsupported,
    /// It was unplugged or stopped.
    Stopped,
    /// It could not be used for another reason.
    Failed,
    /// The media server takes no camera from this user now (no permission,
    /// the AFK channel, a timeout).
    NotAllowed,
    /// It could not be sent to the call.
    NotSent,
}

/// One participant's voice state (`voice_state`, roster entries).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VoiceParticipant {
    /// The voice channel.
    pub channel: ChannelId,
    /// The user.
    pub user: UserId,
    /// Self-muted.
    pub muted: bool,
    /// Self-deafened.
    pub deafened: bool,
    /// Muted by a moderator.
    pub server_muted: bool,
    /// Deafened by a moderator.
    pub server_deafened: bool,
    /// Camera on.
    pub camera: bool,
    /// Screen share on.
    pub screenshare: bool,
}

/// A peer's E2EE announce as relayed by the server (`voice_e2ee_announce`).
/// Key material stays base64 text here; `owncord-crypto` parses and verifies
/// it inside the engine.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PeerAnnounce {
    /// The announcing user.
    pub user: UserId,
    /// Ephemeral ECDH public key (base64).
    pub public_key: Arc<str>,
    /// Identity signature over the key (base64, P1363).
    pub signature: Arc<str>,
    /// The announcing device's identity key, when sent.
    pub identity_public_key: Option<Arc<str>>,
    /// Decodable video codecs; empty means `vp8`, `h264`.
    pub video_decode: Vec<Arc<str>>,
    /// The peer holds two key slots.
    pub key_slots: bool,
    /// The peer unwraps v3 offers.
    pub bound_offers: bool,
}

/// A wrapped room key relayed to this client (`voice_e2ee_offer`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PeerOffer {
    /// The sender (the key holder, if honest).
    pub from: UserId,
    /// Wrapped key (base64).
    pub encrypted_key: Arc<str>,
    /// GCM IV (base64).
    pub iv: Arc<str>,
}

/// Why a call ended or must end.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DisconnectReason {
    /// The user left.
    UserLeft,
    /// `voice_disconnected` "Call moved to another device": sets
    /// [`CallOwnership::ElsewhereOnAccount`] and never triggers a rejoin.
    MovedToOtherDevice,
    /// A moderator disconnected the user.
    Kicked,
    /// The session ended (sign-out, server switch, shutdown).
    SessionEnded,
    /// The media connection was lost and could not be recovered.
    ConnectionLost,
    /// The SDK reported removal or a duplicate identity; the orchestrator
    /// waits for signalling before any rejoin.
    RemovedByServer,
    /// Another reason, as sanitised server text.
    Other(Arc<str>),
}

/// Signalling for the current call, produced by core from server frames and
/// routed by the client (section 9.2). Roster changes and E2EE frames keep
/// their relative order.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum VoiceInboundEvent {
    /// `voice_token`: accepted only for the one outstanding join.
    Token {
        /// The channel the token is for.
        channel: ChannelId,
        /// The `voice_join` request it answers, when the reply carries it.
        request_id: Option<RequestId>,
        /// Signalling URL as the server sent it (validated by the engine
        /// with `owncord_parse::voice::validate_voice_url`, TLS-7).
        url: Arc<str>,
        /// Pre-3.1 loopback-only direct URL; usually empty.
        direct_url: Option<Arc<str>>,
        /// The access token.
        token: VoiceToken,
        /// Initial E2EE role.
        role: KeyRole,
    },
    /// A participant joined or changed state.
    State(VoiceParticipant),
    /// A participant left a channel.
    Left {
        /// The channel.
        channel: ChannelId,
        /// The user.
        user: UserId,
    },
    /// A full roster snapshot (join, resume, `ready` diff).
    Roster {
        /// The channel.
        channel: ChannelId,
        /// Everyone in it.
        participants: Vec<VoiceParticipant>,
    },
    /// The queue to the orchestrator overflowed or a gap was seen: rebuild
    /// the call state from this snapshot (section 3.3).
    Resync {
        /// The channel.
        channel: ChannelId,
        /// Everyone in it.
        participants: Vec<VoiceParticipant>,
        /// Their latest announces, so a resync never loses a peer's key.
        /// Filled once core keeps announces (next lane A change); empty
        /// until then.
        announces: Vec<PeerAnnounce>,
        /// Offers may have been lost too: the engine re-announces, which
        /// makes the holder offer again.
        lost: bool,
    },
    /// This user was moved to another channel.
    Moved {
        /// The new channel.
        to: ChannelId,
    },
    /// This connection's call ended on the server side.
    Disconnected(DisconnectReason),
    /// A peer's E2EE announce.
    Announce(PeerAnnounce),
    /// A wrapped room key for this client.
    Offer(PeerOffer),
    /// `voice_speaking`: the ring a peer reports for itself; `None` hands it
    /// back to the media server's detection.
    Speaking {
        /// The peer.
        user: UserId,
        /// Lit, dark or no verdict.
        speaking: Option<bool>,
    },
}

/// A [`VoiceInboundEvent`] tagged with the session it came from.
#[derive(Debug, Clone)]
pub struct VoiceInbound {
    /// The sign-in that produced it.
    pub session_id: SessionId,
    /// The event.
    pub event: VoiceInboundEvent,
}

/// What the open microphone hears now (the settings' level bar): after the
/// processing and the input volume, as the voice gate compares it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MicLevel {
    /// The loudest 10 ms since the last reading, in dBFS.
    pub level_db: f32,
    /// Where the voice gate opens, in dBFS; `None` when no gate runs.
    pub threshold_db: Option<f32>,
    /// The gate is open: this would be sent.
    pub open: bool,
}

/// Push-to-talk: whether the microphone sends
/// ([`crate::VoiceEngine::set_talk`]). It never lifts a mute.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TalkGate {
    /// Not in use: the sensitivity decides.
    #[default]
    Off,
    /// The key is down: everything is sent.
    Held,
    /// The key is up: nothing is sent.
    Released {
        /// How long a microphone the key held open goes on sending, so the
        /// tail of a word is not cut.
        delay_ms: u16,
    },
}

/// What the client tells the engine. Each names the owner it is for; the
/// engine ignores directives for an owner other than its current one.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum VoiceDirective {
    /// Join the room for `owner` with a fresh ephemeral key (section 9.4).
    /// The call starts muted and deafened: nothing is captured, published
    /// or played until the client sends [`VoiceDirective::SetMuted`] and
    /// [`VoiceDirective::SetDeafened`] for it (the orchestrator sends both
    /// right after each `Connect`).
    Connect {
        /// The call.
        owner: VoiceOwner,
        /// Signalling URL (validated by the engine, TLS-7).
        url: Arc<str>,
        /// Access token.
        token: VoiceToken,
        /// Initial E2EE role.
        initial_role: KeyRole,
        /// Devices to open.
        devices: DeviceSelection,
        /// E2EE identity and pins for this call.
        security: CallSecurity,
    },
    /// Signalling for the current call.
    Signal {
        /// The call.
        owner: VoiceOwner,
        /// The event.
        event: VoiceInboundEvent,
    },
    /// Re-announce, recompute the key holder and re-offer after a socket
    /// resume while the call is held here (section 4.5 step 7).
    Resumed {
        /// The call.
        owner: VoiceOwner,
    },
    /// Replace the access token (`voice_token_refresh`).
    RefreshToken {
        /// The call.
        owner: VoiceOwner,
        /// New token.
        token: VoiceToken,
    },
    /// The bit rate the server wants the microphone sent with
    /// (`voice_config`); used from the next publish on.
    SetMicBitrate {
        /// The call.
        owner: VoiceOwner,
        /// Bit/s, as the server sent it.
        bitrate: u32,
    },
    /// Turn the camera on or off (a call starts with it off). It comes back
    /// by itself when the media connection does.
    SetCamera {
        /// The call.
        owner: VoiceOwner,
        /// On.
        on: bool,
    },
    /// The most the server lets a person send in video, in bit/s (`0`: no
    /// limit, as a call starts).
    SetVideoCap {
        /// The call.
        owner: VoiceOwner,
        /// Bit/s.
        bps: u64,
    },
    /// Mute or unmute the microphone (a call starts muted).
    SetMuted {
        /// The call.
        owner: VoiceOwner,
        /// Muted.
        muted: bool,
    },
    /// Deafen or undeafen (a call starts deafened).
    SetDeafened {
        /// The call.
        owner: VoiceOwner,
        /// Deafened.
        deafened: bool,
    },
    /// Local playback volume of one peer.
    SetPeerVolume {
        /// The call.
        owner: VoiceOwner,
        /// The peer.
        user: UserId,
        /// Volume.
        volume: PeerVolume,
    },
    /// Local playback volumes of several peers at once: the ones saved for
    /// the call's server, sent right after its `Connect`. They need not be
    /// in the call; a peer not named plays at its last volume, or at
    /// [`PeerVolume::DEFAULT`].
    SetPeerVolumes {
        /// The call.
        owner: VoiceOwner,
        /// Each peer's volume.
        volumes: Arc<[(UserId, PeerVolume)]>,
    },
    /// Plays exactly these shared sounds from now on, each at its volume (a
    /// call starts with none). They need not be shared yet; one that is not
    /// named, or at volume 0, is not received either.
    Hear {
        /// The call.
        owner: VoiceOwner,
        /// Each sound to play.
        sounds: Arc<[(SoundSource, PeerVolume)]>,
    },
    /// Shares a sound of this computer (a call starts with none), or stops
    /// that with `None`. Another target takes the place of the one before.
    /// It comes back by itself when the media connection does.
    ShareSound {
        /// The call.
        owner: VoiceOwner,
        /// Shared as this.
        sound: SharedSound,
        /// Whose sound.
        target: Option<SoundTarget>,
    },
    /// Shares a screen or window (a call starts with none), changes how the
    /// running share is sent, or stops it with `None`. It comes back by
    /// itself when the media connection does. Its sound is a
    /// [`Self::ShareSound`] of its own.
    ShareScreen {
        /// The call.
        owner: VoiceOwner,
        /// What to share, and how.
        share: Option<ScreenShare>,
    },
    /// Whether somebody watches the shared screen (a call starts with
    /// `true`). With nobody for a while only a few pictures go out, until
    /// somebody watches again.
    ScreenWatched {
        /// The call.
        owner: VoiceOwner,
        /// Somebody does.
        watched: bool,
    },
    /// The user confirmed or removed one of `user`'s pinned keys: the engine
    /// re-reads the pins, re-checks the peer's announce, sends a new
    /// [`VoiceOutputKind::Peer`], and stops or resumes offering to it.
    PinsChanged {
        /// The call.
        owner: VoiceOwner,
        /// The peer.
        user: UserId,
    },
    /// Switch devices (also outside a call, for the next one).
    SetDevices(DeviceSelection),
    /// Process audio like this from now on (also outside a call, for the
    /// next one). An engine starts with [`AudioProcessing::default`].
    SetProcessing(AudioProcessing),
    /// Send video like this from now on (also outside a call, for the next
    /// one). An engine starts with [`VideoSettings::default`].
    SetVideo(VideoSettings),
    /// Keeps the microphone open outside a call, so that
    /// [`crate::VoiceEngine::mic_level`] has something to show; nothing is
    /// sent. A call opens and closes the microphone by its own rules: muted,
    /// it stays closed.
    WatchMicrophone(bool),
    /// Leave the room, unpublish, zeroize keys (E2E-4).
    Disconnect {
        /// The call.
        owner: VoiceOwner,
        /// Why.
        reason: DisconnectReason,
    },
}

/// A frame the engine asks the client to send on the server socket.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum OutboundSignal {
    /// `voice_e2ee_announce` (always with `identity_public_key`,
    /// `key_slots`, `bound_offers` and `video_decode`, section 5.2).
    Announce {
        /// Ephemeral ECDH public key (base64).
        public_key: Arc<str>,
        /// Identity signature (base64, P1363).
        signature: Arc<str>,
        /// This device's identity key (base64).
        identity_public_key: Arc<str>,
        /// Decodable codecs.
        video_decode: Vec<Arc<str>>,
        /// Two key slots supported.
        key_slots: bool,
        /// v3 offers supported.
        bound_offers: bool,
    },
    /// `voice_e2ee_offer` to one peer.
    Offer {
        /// The recipient.
        target: UserId,
        /// Wrapped key (base64).
        encrypted_key: Arc<str>,
        /// GCM IV (base64).
        iv: Arc<str>,
    },
    /// `voice_speak`: this client's own ring; `None` tells the others to go
    /// back to the media server's detection.
    Speak(Option<bool>),
    /// `voice_watch`: whose screen shares and music are watched.
    Watch {
        /// Watched screen sharers.
        screens: Vec<UserId>,
        /// Music sharer listened to.
        music: Option<UserId>,
    },
}

/// Engine connection state for the current call.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EngineState {
    /// Joining the room.
    Connecting,
    /// In the room; `secured` once the room key is in use (E2E-5: never
    /// shown as secured before).
    Connected {
        /// Media is end-to-end encrypted with a verified key.
        secured: bool,
    },
    /// Media reconnecting.
    Reconnecting,
    /// Left the room.
    Disconnected(DisconnectReason),
}

/// What one direction of a call's media carries: sound, camera and screen
/// together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Traffic {
    /// Media bytes in one second, over the time since the last statistics.
    pub bytes_per_sec: u32,
    /// Media packets of the streams that run now, each since it started; a
    /// stream that ends takes its packets with it.
    pub packets: u64,
    /// Every byte on the wire over the network path that carried the most;
    /// starts over when the room is connected again.
    pub total_bytes: u64,
}

/// Periodic call statistics, sent every two seconds while in the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VoiceStats {
    /// Round trip to the media server, ms; `None` before the connection
    /// measured one.
    pub rtt_ms: Option<u32>,
    /// Recent audio packet loss, per mille: the worse of what this client
    /// receives and what the media server receives from it.
    pub packet_loss_permille: u16,
    /// Worst jitter of an audio stream that carried packets since the last
    /// statistics, ms, in either direction.
    pub jitter_ms: u16,
    /// From this client to the media server.
    pub sent: Traffic,
    /// From the media server to this client.
    pub received: Traffic,
    /// Outbound audio bitrate, bit/s.
    pub audio_send_bps: u32,
    /// Sound from someone else in the call was decoded since the statistics
    /// before these; not set by silence, or by gaps the decoder filled in.
    pub audio_heard: bool,
}

/// How a device class does in a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DeviceStatus {
    /// Works again after [`DeviceStatus::Missing`] or
    /// [`DeviceStatus::Failed`].
    Working,
    /// The device in use went away or kept stopping, or the chosen one did
    /// not open; another one took over.
    Switched,
    /// The OS lists no device of this kind.
    Missing,
    /// Devices are listed, but none can be used.
    Failed,
}

/// A device class changed how it does, sent once per change. A call starts
/// with every device assumed to work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DeviceReport {
    /// Which class.
    pub kind: DeviceKind,
    /// How it does now.
    pub status: DeviceStatus,
}

/// How far a peer's announce is trusted (shown next to the peer; never
/// "verified" without a pinned key and a good signature, E2E-5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PeerTrust {
    /// The signature verified against a pinned key the user has confirmed
    /// (or that was pinned on first sight). A pinned key still waiting for
    /// confirmation stays [`PeerTrust::NewDevice`], in every call.
    Verified,
    /// The signature verified against a key seen for the first time for
    /// this peer, now pinned (trust on first use).
    FirstSight,
    /// The signature verified against a new key of an already pinned peer:
    /// another of their devices, pinned and waiting for the user to confirm.
    NewDevice,
    /// The announce did not verify (bad signature, malformed, or no
    /// identity key): no key is exchanged with this peer.
    Unverified,
    /// The signature verified against a new key, but the peer already has
    /// five pinned keys: no key is exchanged until the user confirms this
    /// key (which replaces the oldest) after comparing safety numbers.
    Blocked,
    /// The pin store could not be read or written: no key is exchanged.
    StoreFailed,
}

/// A peer's E2EE standing, sent when it changes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PeerSecurity {
    /// The peer.
    pub user: UserId,
    /// Trust in the peer's current announce.
    pub trust: PeerTrust,
    /// The safety number (`"AB12 CD34 ..."`) of the key the peer announced
    /// with, when it parsed (for `Blocked`, the new key to compare).
    pub safety_number: Option<Arc<str>>,
    /// The public identity key (base64) `safety_number` belongs to: what a
    /// user who compared the number confirms. Set exactly when it is.
    pub key: Option<Arc<str>>,
}

/// What kind of E2EE failure happened (mirrors `owncord-crypto`'s error
/// kinds without depending on that crate, section 2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum E2eeFailure {
    /// Malformed key material or offer.
    BadFormat,
    /// An announce signature did not verify.
    BadSignature,
    /// A peer's identity key is not pinned or exceeds the pin set.
    UnpinnedKey,
    /// An offer's epoch went backwards.
    EpochRollback,
    /// A v3 offer's sender/recipient binding did not match.
    Binding,
    /// No room key: nothing is published (fail closed, E2E-5).
    NoRoomKey,
}

/// Engine errors (section 6.1).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum VoiceError {
    /// The access token expired; the orchestrator refreshes it.
    #[error("voice token expired")]
    TokenExpired,
    /// The room could not be joined.
    #[error("could not connect to the voice server")]
    Connect,
    /// End-to-end encryption failed.
    #[error("voice encryption failed: {0:?}")]
    E2ee(E2eeFailure),
    /// The microphone could not be sent to the call. The engine tries again;
    /// said once per run of failures.
    #[error("the microphone could not be sent to the call")]
    Microphone,
    /// The camera went off by itself; a [`CameraState::Off`] follows.
    #[error("the camera is off: {0:?}")]
    Camera(CameraProblem),
    /// The camera the user picked during a call does not work. The one
    /// before it stays, and is the one to use from now on.
    #[error("the chosen camera does not work, the one before it stays")]
    CameraKept {
        /// The one picked; `None` is the system's default, here and below.
        wanted: Option<DeviceId>,
        /// The one that stays.
        kept: Option<DeviceId>,
    },
    /// A shared sound stopped by itself; a [`SoundShareState::Off`] follows.
    #[error("the shared sound stopped: {1:?}")]
    SoundShare(SharedSound, SoundShareProblem),
    /// The shared screen stopped by itself; a [`ScreenShareState::Off`]
    /// follows.
    #[error("the shared screen stopped: {0:?}")]
    ScreenShare(ScreenShareProblem),
    /// The screen or window the user picked in place of another does not
    /// work, and the one before it is still shared.
    #[error("the chosen screen cannot be shared, the one before it still is")]
    ScreenShareKept {
        /// The one picked.
        picked: ScreenSource,
        /// The one that is shared.
        kept: ScreenSource,
    },
    /// A newer join replaced this one.
    #[error("superseded by a newer join")]
    Superseded,
    /// The account's call is held on another device.
    #[error("the call is held on another device")]
    HeldElsewhere,
}

/// What the engine produced.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum VoiceOutputKind {
    /// A frame to send on the server socket.
    Frame(OutboundSignal),
    /// A state change.
    State(EngineState),
    /// Statistics.
    Stats(VoiceStats),
    /// An error.
    Error(VoiceError),
    /// A peer's E2EE standing changed.
    Peer(PeerSecurity),
    /// A peer that had a standing left the call. It has none until the next
    /// [`Self::Peer`], also when it is back at once.
    PeerGone(UserId),
    /// Everyone who speaks in the call now, this user included, by user id;
    /// sent when it changes. A client drops it when the call leaves
    /// [`EngineState::Connected`].
    Speaking(Arc<[UserId]>),
    /// What a shared sound of this client does now, sent when it changes. A
    /// call starts with both [`SoundShareState::Off`].
    SoundShare(SharedSound, SoundShareState),
    /// What this client's shared screen does now, sent when it changes. A
    /// call starts with [`ScreenShareState::Off`].
    ScreenShare(ScreenShareState),
    /// The sounds others share in the call now, in order, played or not;
    /// sent when it changes. A call starts with none.
    SharedSounds(Arc<[SoundSource]>),
    /// A device class failed, was replaced or works again.
    Device(DeviceReport),
    /// What this client's camera does now, sent when it changes. A call
    /// starts with [`CameraState::Off`].
    Camera(CameraState),
    /// Whether the media server takes no microphone from this user now
    /// (no permission to speak, the AFK channel, a moderator's mute). A
    /// call starts with `false`; sent when it changes.
    ListenOnly(bool),
    /// What else the media server takes from this user now. A call starts
    /// with all of it; sent when it changes.
    ShareRights(ShareRights),
}

/// One engine output, tagged with the call it belongs to.
#[derive(Debug, Clone)]
pub struct VoiceOutput {
    /// The call.
    pub owner: VoiceOwner,
    /// The output.
    pub kind: VoiceOutputKind,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_never_reach_debug() {
        let t = VoiceToken(SecretString::from("lk-jwt-sentinel"));
        let event = VoiceInboundEvent::Token {
            channel: ChannelId::new(1).unwrap(),
            request_id: None,
            url: Arc::from("/livekit"),
            direct_url: None,
            token: t.clone(),
            role: KeyRole::Member,
        };
        let shown = format!("{t:?} {event:?}");
        assert!(!shown.contains("lk-jwt-sentinel"), "{shown}");
    }

    #[test]
    fn volume_is_clamped_and_attempts_advance() {
        assert_eq!(PeerVolume::new(500).percent(), 200);
        assert_eq!(PeerVolume::DEFAULT.percent(), 100);
        assert_eq!(JoinAttempt(1).next(), JoinAttempt(2));
        assert_eq!(JoinAttempt(u64::MAX).next(), JoinAttempt(u64::MAX));
        assert_eq!(CallOwnership::default(), CallOwnership::None);
    }
}
