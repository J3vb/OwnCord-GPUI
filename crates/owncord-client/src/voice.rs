//! Voice orchestration and call ownership (section 9.2), step-1 skeleton.
//!
//! The orchestrator turns user intent and core's [`VoiceSignal`]s into
//! session commands and engine directives. It owns the one call of the
//! process and the per-session [`CallOwnership`]. All state sits behind one
//! `std::sync::Mutex` that is never held across `.await`; engine `submit`
//! and session commands are non-blocking, so they run under it, which keeps
//! directives in the order the decisions were made. The ownership `watch`
//! is published after the state lock is released (no other lock is taken
//! under it); a generation number keeps the latest decision's map.
//!
//! Rules kept here:
//! - one `voice_join` outstanding per session; a `voice_token` is accepted
//!   only for it (by request id, otherwise by channel);
//! - `user_initiated` only for a user click;
//! - out of a held call a join is a switch: only `voice_join` is sent, and
//!   the call goes on until the server left it (its `voice_leave`) or grants
//!   the new channel; a refusal leaves the call as it was. Between two
//!   sessions the old call is left once the new one is granted;
//! - a join waits [`JOIN_ANSWER_WAIT`] for its answer, then it is given up;
//!   one whose connection drops first is given up at once, with a
//!   `voice_leave`, or, out of a held call, joined again when the server
//!   turns out to have made the switch;
//! - the call's access token is refreshed every [`REFRESH_EVERY`] and after
//!   a reconnect, so the engine can always rejoin the room;
//! - "Call moved to another device" sets `ElsewhereOnAccount` and never
//!   rejoins; a roster that lists the user without a local call sets
//!   `ElsewhereOnAccount`, never a leave;
//! - `voice_leave` for a call held here, and for a join this client gave up
//!   on (the user left before the token came, a token arrived for no
//!   outstanding join, the session ended with a join outstanding): on a
//!   socket with no membership the server does nothing with it;
//! - the server ending the call (a `voice_leave` broadcast for the user in
//!   the held channel) ends the held call without a `voice_leave`; one about
//!   an earlier stay in the channel does not;
//! - a call the server let go because the connection was away too long (a
//!   `ready` roster without the user, or their `voice_leave` replayed to a
//!   resumed socket or met while the room is lost) is joined again with one
//!   ordinary `voice_join`, which the server refuses after a kick or move.
//!   After an absence of more than [`REJOIN_WITHIN`] the call is over;
//! - a session that ends for good (signed out, banned) ends its call here at
//!   once;
//! - an engine that gives a call up (the room, or its encryption) ends it
//!   here too, with a `voice_leave`;
//! - after a `server_restart` drop, or a `voice_moved`, a call held here
//!   (or a join still outstanding, as a join-to-create hub is answered with
//!   `voice_moved` reason `temp_room`) rejoins with one ordinary
//!   `voice_join`, decided under the lock;
//! - a `voice_leave` the session's command queue had no room for stays
//!   pending: it is queued before the session's next join, on its next
//!   signal, or at teardown (owed when it cannot be written there);
//! - a join reserves room in the session's command queue for everything it
//!   queues there before it ends a held call or bumps the attempt, so a
//!   `Busy` answer changes nothing;
//! - a `Resync` that stands in for dropped call signals ends a held call
//!   the roster no longer lists and gives up an outstanding join with a
//!   `voice_leave`;
//! - a call signal the engine refuses as busy is owed to the held call and
//!   rebuilt by a resync core is asked for, so the engine still gets every
//!   peer's latest announce (a refused offer makes that resync lossy, and
//!   the engine announces again);
//! - the user's mute, deafen and per-peer volumes are kept here and handed
//!   to the engine right after each `Connect` (a first join and every
//!   rejoin), in order behind it, so a call never starts in another state
//!   than the user's; a change while a call is held goes to it at once;
//! - the user's own mute and deafen reach the server too (`voice_mute`,
//!   `voice_deafen`) so the others see them: at once on a change while a
//!   call is held, and restated whenever the server's row for the user can
//!   differ (after a `Connect`, the server writes the row's own mute and
//!   deafen fresh and restores a moderator's; after a `ready` or resync
//!   roster, which shows the row; after a socket resumed by replay),
//!   except where a moderator's mute or deafen is in force (the current
//!   client's `restateSelfVoiceState`);
//! - the user's camera and shared screen are on in the engine first and then
//!   told to the server (`voice/videos.rs`);
//! - a peer's own speaking ring (`voice_speaking`) is worth nothing late:
//!   one the engine has no room for is dropped, without a resync;
//! - what the user has to be told once (a refused join, a call ended or
//!   moved by the server, a device that fails) goes out as [`VoiceNotice`];
//! - [`CallStatus`] tells the UI about the call: a join waiting for its
//!   token, or the held call with what the engine last reported for it.
//!
//! Engine frames (E2EE announce and offers, speaking, watch) go to the held
//! call's session; frames for another call are counted and dropped. The lock
//! of the saved volumes ([`ServerVolumes`]) is a leaf taken under the state
//! lock.

mod sounds;
mod videos;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use owncord_core::{
    Busy, CommandRoom, LeaveOutcome, SessionCommand, SessionHandle, VoiceFrame, VoiceSignal,
    new_request_id,
};
use owncord_crypto::IdentityKey;
use owncord_proto::payloads::{
    Auth, CallEnd, VoiceDeafen, VoiceE2eeAnnounceIn, VoiceE2eeAnnounceOut, VoiceE2eeOfferOut,
    VoiceMute, VoiceQuality, VoiceSpeak, VoiceStateRow, VoiceTokenRefresh, VoiceWatch,
    VoiceWatching,
};
use owncord_proto::{ChannelId, RequestId, SessionId, UserId, WsErrorCode};
use owncord_voice_api::{
    CallOwnership, CallSecurity, CameraProblem, CameraState, DeviceKind, DeviceReport,
    DeviceSelection, DeviceStatus, DisconnectReason, EngineState, JoinAttempt, KeyRole,
    OutboundSignal, PeerAnnounce, PeerOffer, PeerSecurity, PeerTrust, PinBook, ScreenShareProblem,
    ScreenShareState, ScreenSource, ShareRights, SharedSound, SoundShareProblem, SoundShareState,
    SoundSource, Traffic, VoiceDirective, VoiceEngine, VoiceError, VoiceInboundEvent, VoiceOutput,
    VoiceOutputKind, VoiceOwner, VoiceParticipant, VoiceToken,
};
use secrecy::SecretString;
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::error::ClientError;
use crate::peer_volumes::{PeerSound, ServerVolumes};

/// Call ownership of every live session.
pub type OwnershipMap = BTreeMap<SessionId, CallOwnership>;

/// What the engine last reported for the held call (the voice panel,
/// UI-11).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CallMedia {
    /// The engine's latest state; `None` until it reports one.
    pub state: Option<EngineState>,
    /// The failure that ended the media, if any: a room that could not be
    /// joined or kept ([`VoiceError::Connect`]), end-to-end encryption
    /// ([`VoiceError::E2ee`]) or the call held elsewhere. Cleared when the
    /// engine connects again.
    pub error: Option<VoiceError>,
    /// The engine was connected in this call at least once.
    pub was_connected: bool,
    /// Round trip to the media server, from the engine's statistics.
    pub rtt_ms: Option<u32>,
    /// How often the engine's statistics said that sound from someone else
    /// arrived, in this room (the connection test waits for one more).
    pub heard: u32,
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
    /// What else the media server takes from this user now.
    pub rights: ShareRights,
    /// How far everyone else's identity is trusted, once their announce was
    /// checked in this call.
    pub peers: Arc<BTreeMap<UserId, PeerSecurity>>,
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
    fn note(&mut self, kind: &VoiceOutputKind, me: Option<UserId>) {
        match kind {
            VoiceOutputKind::State(state) => {
                if matches!(state, EngineState::Connected { .. }) {
                    self.was_connected = true;
                    self.error = None;
                } else {
                    // Both were about the room that is gone.
                    self.speaking = Arc::default();
                    self.own_speaking = false;
                    self.rtt_ms = None;
                    self.heard = 0;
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
                self.loss_permille = stats.packet_loss_permille;
                self.jitter_ms = stats.jitter_ms;
                (self.sent, self.received) = (stats.sent, stats.received);
                self.measured = self.measured.saturating_add(1);
            }
            VoiceOutputKind::Error(
                e @ (VoiceError::Connect | VoiceError::E2ee(_) | VoiceError::HeldElsewhere),
            ) => self.error = Some(e.clone()),
            VoiceOutputKind::Speaking(users)
                if matches!(self.state, Some(EngineState::Connected { .. })) =>
            {
                self.speaking = users.clone();
                self.own_speaking = me.is_some_and(|me| users.contains(&me));
            }
            VoiceOutputKind::ListenOnly(on) => self.listen_only = *on,
            VoiceOutputKind::Device(report) if report.kind == DeviceKind::AudioInput => {
                self.no_microphone =
                    matches!(report.status, DeviceStatus::Missing | DeviceStatus::Failed);
            }
            VoiceOutputKind::ShareRights(rights) => self.rights = *rights,
            VoiceOutputKind::Peer(peer) => {
                Arc::make_mut(&mut self.peers).insert(peer.user, peer.clone());
            }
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
    fn peer_left(&mut self, user: UserId) {
        if self.peers.contains_key(&user) {
            Arc::make_mut(&mut self.peers).remove(&user);
        }
    }
}

/// Something about voice the user has to be told once; the words are the
/// UI's.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum VoiceNotice {
    /// A join did not go through. A call held meanwhile goes on.
    JoinRefused {
        /// The session it was sent on.
        session: SessionId,
        /// The voice channel.
        channel: ChannelId,
        /// Why the server refused it; `None` when no answer came.
        code: Option<WsErrorCode>,
    },
    /// The server ended the call held here, or a call lost with the
    /// connection could not be joined again.
    Disconnected {
        /// The call's session.
        session: SessionId,
        /// The call's channel.
        channel: ChannelId,
        /// Why.
        end: CallEnd,
    },
    /// The call ended because the server was not heard for longer than
    /// [`REJOIN_WITHIN`]: this client does not join it again by itself.
    EndedWhileAway {
        /// The call's session.
        session: SessionId,
        /// The call's channel.
        channel: ChannelId,
    },
    /// The call held here could not be joined or kept, and was left.
    Failed {
        /// The call's session.
        session: SessionId,
        /// The call's channel.
        channel: ChannelId,
        /// What went wrong.
        error: VoiceError,
        /// The call was up before.
        was_connected: bool,
    },
    /// The server moved the call held here to another channel; this client
    /// follows it there.
    Moved {
        /// The call's session.
        session: SessionId,
        /// The new channel.
        to: ChannelId,
        /// The moderator who did it, if one did.
        by: Option<UserId>,
        /// Moved to the AFK channel for being idle.
        afk: bool,
    },
    /// A device class failed or was replaced during the call (never
    /// [`DeviceStatus::Working`]).
    Device(DeviceReport),
    /// The microphone could not be sent to the call; it is tried again.
    MicrophoneNotSent,
    /// Someone in the call uses a key not seen before, next to the ones
    /// trusted for them. The call goes on; said once per key while the
    /// session lives.
    PeerKeyChanged {
        /// The call's session.
        session: SessionId,
        /// Whose key it is.
        user: UserId,
    },
    /// The camera went off by itself.
    Camera(CameraProblem),
    /// The camera picked during the call does not work: the one before it
    /// stays, and is the chosen one again.
    CameraKept,
    /// The shared screen stopped by itself.
    ScreenShare(ScreenShareProblem),
    /// The screen or window picked in place of another does not work: the one
    /// before it is still shared.
    ScreenShareKept,
    /// The server did not take the shared screen, which is off again; the
    /// call goes on.
    ScreenShareRefused {
        /// The call's session.
        session: SessionId,
        /// The call's channel.
        channel: ChannelId,
        /// The refusal code, when this build knows it.
        code: Option<WsErrorCode>,
    },
    /// A sound this user shared stopped by itself.
    SoundShare(SharedSound, SoundShareProblem),
    /// The server did not take the camera, which is off again; the call
    /// goes on.
    CameraRefused {
        /// The call's session.
        session: SessionId,
        /// The call's channel.
        channel: ChannelId,
        /// Why, when this build knows the code.
        code: Option<WsErrorCode>,
    },
}

/// Notices waiting for the UI at most; one more is dropped and counted.
const NOTICE_QUEUE: usize = 16;

/// How long a join waits for its token or refusal. The server answers in
/// one round trip (the current client's `joinRequest.ts`).
pub const JOIN_ANSWER_WAIT: Duration = Duration::from_secs(15);
/// How often the held call's access token is refreshed: under the server's
/// five-minute token life (the current client's `voiceTokenManager.ts`).
pub const REFRESH_EVERY: Duration = Duration::from_secs(4 * 60);
/// Shortest time between two refreshes, and the wait before asking again
/// when no token came: the server takes one a minute from a user.
pub const REFRESH_GAP: Duration = Duration::from_secs(61);
/// Before a refresh the session's command queue had no room for is tried
/// again.
const REFRESH_BUSY: Duration = Duration::from_secs(1);
/// How long after a resumed socket a `voice_leave` for this user counts as
/// one the replay carried.
const REPLAY_WINDOW: Duration = Duration::from_secs(5);
/// How long a switch whose answer went with the connection can still show in
/// what the server says: it keeps the call of a dropped connection for 15
/// seconds. The user can be in that channel on another device after that.
const CUT_WITHIN: Duration = Duration::from_secs(30);
/// How long an earlier stay's `voice_leave` may trail the token of a later
/// join (the current client's `joinRequest.ts`).
const LEAVE_ECHO_WAIT: Duration = Duration::from_secs(10);
/// How long a call that ended with the connection waits before it is joined
/// again: what else happened to it (moved to another device, a kick) follows
/// its `voice_leave` on the same socket.
pub const LOST_SETTLE: Duration = Duration::from_secs(1);
/// The `voice_leave` of a user who may no longer be in the channel and the
/// `error` that says so go out together, in either order: further apart they
/// are about different things.
const SAME_EVICTION: Duration = Duration::from_secs(2);
/// The longest absence after which a call lost with the connection is joined
/// again. Longer than the engine's own tries (D-256), and the user may have
/// left the PC: a microphone must not open again without them (D-515).
pub const REJOIN_WITHIN: Duration = Duration::from_secs(5 * 60);
/// Stays remembered per session at most.
const MAX_STAYS: usize = 8;

/// Where the process's one call is, for the UI.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[expect(
    clippy::large_enum_variant,
    reason = "one at a time, and the media in it is mostly shared pointers"
)]
pub enum CallStatus {
    /// No call, and no join waiting.
    #[default]
    Idle,
    /// A `voice_join` waits for its token.
    Joining {
        /// The session it was sent on.
        session: SessionId,
        /// The voice channel.
        channel: ChannelId,
        /// The server moved the user there; they did not pick it.
        moved: bool,
        /// What a lost call goes on with once it is joined again.
        resumes: Resumes,
    },
    /// This client holds the call.
    Held {
        /// The call.
        owner: VoiceOwner,
        /// What the engine reported for it.
        media: CallMedia,
        /// The server moved the user there; they did not pick it.
        moved: bool,
    },
}

/// What the user shared in a call that was lost with the connection, and
/// shares again once it is back, unless they stop it before.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Resumes {
    /// A screen or window.
    pub screen: bool,
    /// Music.
    pub music: bool,
}

/// The server's row for this user in the held call: what it shows the
/// others.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct OwnRow {
    muted: bool,
    deafened: bool,
    server_muted: bool,
    server_deafened: bool,
    camera: bool,
    screen: bool,
}

impl OwnRow {
    fn of(row: &VoiceStateRow) -> Self {
        Self {
            muted: row.muted,
            deafened: row.deafened,
            server_muted: row.server_muted,
            server_deafened: row.server_deafened,
            camera: row.camera,
            screen: row.screenshare,
        }
    }
}

/// What this client last queued to the server about its own mute and deafen
/// in the held call, per field; `None` where the server's row is
/// the better guess (no frame since the row was last read as a whole). And
/// whom it watches and hears; `None` when that must be said again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Told {
    muted: Option<bool>,
    deafened: Option<bool>,
    watching: Option<(Vec<UserId>, Option<UserId>)>,
}

/// The server takes at most this many `voice_mute`, as many `voice_deafen`
/// as many `voice_camera` and as many `voice_screenshare` per [`SELF_FRAME_WINDOW`] from one user, and
/// of `voice_watch` ten in five seconds, which is no less.
const SELF_FRAMES_PER_WINDOW: usize = 2;
/// The server's window is one second; the margin covers the frames
/// arriving closer together than they were sent.
const SELF_FRAME_WINDOW: Duration = Duration::from_millis(1_100);

/// The send times of the last own-state frames of one kind.
#[derive(Debug, Default)]
struct SelfBudget(VecDeque<Instant>);

impl SelfBudget {
    /// `Ok` when a frame may go at `now`, else when one may.
    fn check(&self, now: Instant) -> Result<(), Instant> {
        match self.0.front() {
            Some(first) if self.0.len() >= SELF_FRAMES_PER_WINDOW => {
                let free = *first + SELF_FRAME_WINDOW;
                if free <= now { Ok(()) } else { Err(free) }
            }
            _ => Ok(()),
        }
    }

    fn spend(&mut self, now: Instant) {
        if self.0.len() >= SELF_FRAMES_PER_WINDOW {
            self.0.pop_front();
        }
        self.0.push_back(now);
    }
}

/// Diagnostics counters.
#[derive(Debug, Default)]
pub struct VoiceCounters {
    /// Signals dropped because the session's gate was closed.
    pub gated: AtomicU64,
    /// Call frames not sent: over the protocol's limits or a full command
    /// queue.
    pub frames_dropped: AtomicU64,
    /// Peer announces and offers that arrived with no call held here.
    pub unheld_e2ee: AtomicU64,
    /// Tokens that matched no outstanding join.
    pub stray_tokens: AtomicU64,
    /// Call security dropped because `auth_ok` named another user than it
    /// was set for.
    pub security_dropped: AtomicU64,
    /// Engine outputs for an owner that is not the current call.
    pub stale_outputs: AtomicU64,
    /// Directives the engine refused as busy.
    pub engine_busy: AtomicU64,
    /// Resyncs asked of core to rebuild call signals the engine refused.
    pub resyncs_asked: AtomicU64,
    /// Notices the UI had no room for.
    pub notices_dropped: AtomicU64,
}

/// The fields of a [`VoiceSignal::Token`].
#[derive(Debug)]
struct TokenSignal {
    channel: ChannelId,
    request: Option<RequestId>,
    url: String,
    token: SecretString,
    key_holder: bool,
}

/// Why a `voice_join` is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JoinWhy {
    /// The user clicked.
    User,
    /// The server moved the user.
    Moved,
    /// The held call was lost with the connection.
    Lost,
}

#[derive(Debug, Clone, Copy)]
struct Outstanding {
    request: RequestId,
    channel: ChannelId,
    attempt: JoinAttempt,
    /// A moderator (or the server) moved the user there.
    moved: bool,
    why: JoinWhy,
    /// Given up when no answer came by then.
    answer_by: Instant,
    /// The server has this user in a channel nobody here is in: the call
    /// this join switches out of failed here meanwhile, or a join it
    /// replaced was granted. It is left when this join is refused.
    leave_on_refusal: bool,
}

/// A switch whose connection dropped before the answer came: the server may
/// have made it.
#[derive(Debug, Clone, Copy)]
struct CutSwitch {
    join: Outstanding,
    /// When nothing the server says is about it any more.
    until: Instant,
}

/// One `voice_join` this session sent: the stay in `channel` it asked for.
/// A `voice_leave` names only the channel, so the leave of an earlier stay
/// can arrive while the user is back there.
#[derive(Debug, Clone, Copy)]
struct Stay {
    request: RequestId,
    channel: ChannelId,
    /// When its `voice_leave` is no longer expected; set once a later join
    /// was granted.
    expires: Option<Instant>,
    asked: Instant,
    /// The server has answered it.
    answered: bool,
}

/// The held call's access token.
#[derive(Debug, Clone, Copy)]
struct Refresh {
    /// When the next `voice_token_refresh` goes.
    due: Instant,
    /// One was sent and its token has not come yet.
    awaited: bool,
}

#[derive(Debug)]
struct SessionVoice {
    handle: SessionHandle,
    gate_open: bool,
    me: Option<UserId>,
    outstanding: Option<Outstanding>,
    /// The last switch, if the connection dropped before its answer.
    cut: Option<CutSwitch>,
    ownership: CallOwnership,
    /// The gate closed with a join outstanding: teardown sends
    /// `voice_leave`.
    leave_on_teardown: bool,
    /// The server ended the held call in this channel with a `voice_leave`
    /// broadcast at this time; a `voice_moved` that follows rejoins. Cleared
    /// by any join.
    server_left: Option<(ChannelId, Instant)>,
    /// When the server last said during a call here that the user may not do
    /// something, without naming a request. An older server refuses a post
    /// that way too: a call it ends just then for another reason reads as
    /// one for a lost right.
    forbidden_at: Option<Instant>,
    /// A `voice_leave` found the command queue full and is still to be
    /// queued.
    leave_unsent: bool,
    /// E2EE identity and pins for this session's calls; a join is refused
    /// until it is set (E2E-5).
    security: Option<CallSecurity>,
    /// The safety number of the key in `security`.
    own_safety: Option<Arc<str>>,
    /// New keys of others the user was told about
    /// ([`VoiceNotice::PeerKeyChanged`]).
    told_keys: BTreeSet<(UserId, Arc<str>)>,
    /// The identity public key the session sent in `auth`, if any: the key
    /// in `security` must be the same.
    auth_identity: Option<String>,
    /// Playback volumes the user set for people on this session's server
    /// (user ids are per server).
    volumes: ServerVolumes,
    /// The stays the last joins asked for, oldest first, until their
    /// `voice_leave` or refusal.
    stays: VecDeque<Stay>,
    /// The last token that answered a join a later one replaced, with that
    /// join: the call, if the server answers the later join of its channel
    /// `ALREADY_JOINED`.
    spare: Option<(Option<RequestId>, TokenSignal)>,
    /// When the socket last resumed since the held call was granted.
    resumed_at: Option<Instant>,
    /// When the last `voice_token_refresh` was queued.
    refreshed_at: Option<Instant>,
    /// The most the server lets a person send in video, in bit/s (`0`: no
    /// limit).
    video_cap: u64,
    /// As [`CallMedia::watching`]: told before the call is held here, too.
    watching: Arc<[VoiceWatching]>,
}

/// Call signals of the held call the engine refused: a resync from core
/// rebuilds them.
#[derive(Debug, Clone, Copy)]
struct OwedResync {
    /// The call they were for; dropped once another call (or none) is held.
    owner: VoiceOwner,
    /// An offer, or a lossy resync, was among them: the engine is told
    /// signals were lost, so it announces again.
    lost: bool,
    /// A `VoiceResync` is queued on the owner's session and its resync has
    /// not come yet.
    asked: bool,
}

#[derive(Debug)]
struct State {
    sessions: HashMap<SessionId, SessionVoice>,
    /// The process's one call.
    held: Option<VoiceOwner>,
    /// The server moved the user into `held`'s channel.
    held_moved: bool,
    attempt: JoinAttempt,
    /// Call signals of the held call the engine refused.
    resync: Option<OwedResync>,
    /// Directives other than call signals that the engine refused, in
    /// order; nothing is handed to the engine before them. At most the
    /// `Disconnect` of a call the engine joined, then the `Connect`, one
    /// `Resumed`, one `RefreshToken`, one `SetMicBitrate`, one `SetMuted`,
    /// one `SetDeafened`, one `SetVideoCap`, one `SetCamera`, one `Hear`,
    /// one `ShareSound` per sound, one
    /// `SetPeerVolumes` and one `SetPeerVolume` and `PinsChanged` per peer
    /// changed since of the current call.
    pending: VecDeque<VoiceDirective>,
    /// The user muted the microphone (every call, until unmuted).
    muted: bool,
    /// The user deafened (every call, until undeafened).
    deafened: bool,
    /// The engine is being closed: nothing more is handed to it.
    closed: bool,
    /// What the engine reported for `media_owner`'s call.
    media: CallMedia,
    /// The call `media` is about.
    media_owner: Option<VoiceOwner>,
    /// The server's row for this user in the held call, once a roster or
    /// state showed it; `None` after a `Connect` (a fresh row).
    own_row: Option<OwnRow>,
    /// Own-state frames queued for the held call.
    told: Told,
    /// What the engine was last handed for the held call: (muted,
    /// deafened), a moderator's mute and deafen included.
    engine_audio: (bool, bool),
    /// The server's budget for `voice_mute` and `voice_deafen`.
    mute_budget: SelfBudget,
    deafen_budget: SelfBudget,
    watch_budget: SelfBudget,
    /// Whose shared screen the user watches in the held call, by id.
    watching: Vec<UserId>,
    sounds: sounds::HeldSounds,
    videos: videos::OwnVideos,
    /// When an own-state frame held back by the budget may go.
    self_due: Option<Instant>,
    /// The held call's token refresh.
    refresh: Option<Refresh>,
    /// The server let the held call go while this client was not connected
    /// to it; it is joined again at this time, unless it turns out to have
    /// ended for another reason.
    lost: Option<Instant>,
    /// The deadline the client's timer task was last told.
    timer: Option<Instant>,
    /// The call status published last.
    status: CallStatus,
    /// Ownership changed since the last publish.
    changed: bool,
    /// Bumped per publish, under the lock.
    generation: u64,
}

impl State {
    /// The server has the user of `session` in `channel`: the switch to it
    /// that the connection cut off, if there is one and the user is not on
    /// the way to another call since.
    fn take_cut(&mut self, session: SessionId, channel: ChannelId) -> Option<Outstanding> {
        if self.sessions.values().any(|s| s.outstanding.is_some()) {
            return None;
        }
        let now = Instant::now();
        (self.sessions.get_mut(&session)?.cut)
            .take_if(|c| c.join.channel == channel && now < c.until)
            .map(|c| c.join)
    }
}

impl SessionVoice {
    /// Queues `cmd`, in `room` when one was reserved on this session.
    fn command(&self, room: Option<&mut CommandRoom<'_>>, cmd: SessionCommand) -> Result<(), Busy> {
        match room {
            Some(r) => r.send(cmd),
            None => self.handle.command(cmd),
        }
    }

    /// Records the signed-in user. Security set for another user (before
    /// `auth_ok` named this one) is dropped, so later joins are refused, and
    /// an outstanding join is given up: its token then counts as stray and
    /// is left. Returns whether security was dropped.
    fn set_me(&mut self, me: UserId) -> bool {
        self.me = Some(me);
        if self.security.as_ref().is_some_and(|sec| sec.me != me) {
            self.security = None;
            self.own_safety = None;
            self.outstanding = None;
            return true;
        }
        false
    }

    /// The connection is back: what the server did with a switch it cut off
    /// follows now, or never.
    fn cut_is_told(&mut self, now: Instant) {
        if let Some(c) = self.cut.as_mut() {
            c.until = c.until.min(now + REPLAY_WINDOW);
        }
    }

    /// Records the stay a join just queued asks for.
    fn note_stay(&mut self, request: RequestId, channel: ChannelId) {
        if self.stays.len() >= MAX_STAYS {
            self.stays.pop_front();
        }
        self.stays.push_back(Stay {
            request,
            channel,
            expires: None,
            asked: Instant::now(),
            answered: false,
        });
    }

    /// A `voice_token` names no join. The server answers one connection's
    /// joins in order, so it answers the oldest one of its channel that
    /// still waits; returns that join's request.
    fn answers(&mut self, channel: ChannelId, now: Instant) -> Option<RequestId> {
        let at = self.stays.iter().position(|s| {
            s.channel == channel && !s.answered && now < s.asked + JOIN_ANSWER_WAIT
        })?;
        self.answered_up_to(at);
        Some(self.stays[at].request)
    }

    /// The join at `at` has its answer, so every join asked before it has
    /// had one too.
    fn answered_up_to(&mut self, at: usize) {
        for stay in self.stays.iter_mut().take(at + 1) {
            stay.answered = true;
        }
    }

    /// The join `request` was refused: it asked for no stay.
    fn stay_refused(&mut self, request: RequestId) {
        if let Some(at) = self.stays.iter().position(|s| s.request == request) {
            self.answered_up_to(at);
            self.stays.remove(at);
        }
    }

    /// The join `request` was granted: every stay asked for before it ended
    /// on the server, whose `voice_leave` is already on its way.
    fn stay_granted(&mut self, request: RequestId, now: Instant) {
        let Some(granted) = self.stays.iter().position(|s| s.request == request) else {
            return;
        };
        for stay in self.stays.iter_mut().take(granted) {
            stay.expires.get_or_insert(now + LEAVE_ECHO_WAIT);
        }
    }

    /// The user's `voice_leave` for `channel` ends the oldest stay asked
    /// for there. True when that is not the `held` call and a later join of
    /// the channel is out or granted: the leave is not about the call the
    /// user is in, or on the way into (the current client's
    /// `leaveEndsEarlierStay`).
    fn leave_ends_earlier_stay(
        &mut self,
        channel: ChannelId,
        held: Option<RequestId>,
        now: Instant,
    ) -> bool {
        self.stays.retain(|s| s.expires.is_none_or(|at| at > now));
        let Some(oldest) = self.stays.iter().position(|s| s.channel == channel) else {
            return false;
        };
        let ended = self.stays.remove(oldest);
        // Held, left for another channel and on the way back already: the
        // later join is a new stay, but this call is over.
        ended.is_none_or(|s| Some(s.request) != held)
            && self.stays.iter().skip(oldest).any(|s| s.channel == channel)
    }
}

/// The voice orchestrator.
pub struct VoiceOrchestrator {
    engine: Arc<dyn VoiceEngine>,
    devices: watch::Receiver<DeviceSelection>,
    state: Mutex<State>,
    ownership: watch::Sender<OwnershipMap>,
    /// The generation of the map in `ownership`; read and written only
    /// inside the watch's `send_if_modified`.
    published: AtomicU64,
    call: watch::Sender<CallStatus>,
    /// The generation of the status in `call`, as `published`.
    call_published: AtomicU64,
    counters: VoiceCounters,
    /// Woken when something the engine refused is owed; the client's retry
    /// task then calls [`VoiceOrchestrator::retry_owed`] until it is not.
    retry: Notify,
    /// Woken when the next deadline changed; the client's timer task calls
    /// [`VoiceOrchestrator::run_timers`] at
    /// [`VoiceOrchestrator::next_timer`].
    timers: Notify,
    notices: mpsc::Sender<VoiceNotice>,
    /// Taken once by the UI.
    notices_rx: Mutex<Option<mpsc::Receiver<VoiceNotice>>>,
}

impl std::fmt::Debug for VoiceOrchestrator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceOrchestrator").finish_non_exhaustive()
    }
}

/// Most ids a `voice_watch` may carry (protocol.md).
const MAX_WATCHED: usize = 16;
/// Longest key text the server accepts.
const MAX_KEY_TEXT: usize = 128;

/// The wire frame for an engine signal, or `None` when it breaks the
/// server's limits (the server would refuse it).
fn wire_frame(sig: &OutboundSignal) -> Option<VoiceFrame> {
    let key = |t: &Arc<str>| (t.len() <= MAX_KEY_TEXT).then(|| t.to_string());
    Some(match sig {
        OutboundSignal::Announce {
            public_key,
            signature,
            identity_public_key,
            video_decode,
            key_slots,
            bound_offers,
        } => VoiceFrame::Announce(VoiceE2eeAnnounceOut {
            public_key: key(public_key)?,
            signature: key(signature)?,
            identity_public_key: key(identity_public_key)?,
            video_decode: video_decode.iter().map(ToString::to_string).collect(),
            key_slots: *key_slots,
            bound_offers: *bound_offers,
        }),
        OutboundSignal::Offer {
            target,
            encrypted_key,
            iv,
        } => VoiceFrame::Offer(VoiceE2eeOfferOut {
            target_user_id: *target,
            encrypted_key: key(encrypted_key)?,
            iv: key(iv)?,
        }),
        OutboundSignal::Speak(on) => VoiceFrame::Speak(VoiceSpeak { speaking: *on }),
        OutboundSignal::Watch { screens, music } => {
            if screens.len() > MAX_WATCHED {
                return None;
            }
            VoiceFrame::Watch(VoiceWatch {
                user_ids: screens.clone(),
                music_id: *music,
            })
        }
        _ => return None,
    })
}

fn peer_announce(a: &VoiceE2eeAnnounceIn) -> PeerAnnounce {
    PeerAnnounce {
        user: a.user_id,
        public_key: a.public_key.as_str().into(),
        signature: a.signature.as_str().into(),
        identity_public_key: a.identity_public_key.as_deref().map(Arc::from),
        video_decode: a
            .video_decode
            .iter()
            .map(|c| Arc::from(c.as_str()))
            .collect(),
        key_slots: a.key_slots,
        bound_offers: a.bound_offers,
    }
}

fn participant(row: &VoiceStateRow) -> VoiceParticipant {
    VoiceParticipant {
        channel: row.channel_id,
        user: row.user_id,
        muted: row.muted,
        deafened: row.deafened,
        server_muted: row.server_muted,
        server_deafened: row.server_deafened,
        camera: row.camera,
        screenshare: row.screenshare,
    }
}

impl VoiceOrchestrator {
    /// An orchestrator driving `engine` with devices from `devices`.
    pub fn new(engine: Arc<dyn VoiceEngine>, devices: watch::Receiver<DeviceSelection>) -> Self {
        let (notices, notices_rx) = mpsc::channel(NOTICE_QUEUE);
        Self {
            engine,
            devices,
            state: Mutex::new(State {
                sessions: HashMap::new(),
                held: None,
                held_moved: false,
                attempt: JoinAttempt(0),
                resync: None,
                pending: VecDeque::new(),
                muted: false,
                deafened: false,
                closed: false,
                media: CallMedia::default(),
                media_owner: None,
                own_row: None,
                told: Told::default(),
                engine_audio: (false, false),
                mute_budget: SelfBudget::default(),
                deafen_budget: SelfBudget::default(),
                watch_budget: SelfBudget::default(),
                watching: Vec::new(),
                sounds: sounds::HeldSounds::default(),
                videos: videos::OwnVideos::default(),
                self_due: None,
                refresh: None,
                lost: None,
                timer: None,
                status: CallStatus::Idle,
                changed: false,
                generation: 0,
            }),
            ownership: watch::Sender::new(OwnershipMap::new()),
            published: AtomicU64::new(0),
            call: watch::Sender::new(CallStatus::Idle),
            call_published: AtomicU64::new(0),
            counters: VoiceCounters::default(),
            retry: Notify::new(),
            timers: Notify::new(),
            notices,
            notices_rx: Mutex::new(Some(notices_rx)),
        }
    }

    /// The notices for the user; `None` when taken before.
    pub fn take_notices(&self) -> Option<mpsc::Receiver<VoiceNotice>> {
        self.notices_rx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Tells the UI; never waits.
    /// Whether it was queued.
    fn notify_user(&self, notice: VoiceNotice) -> bool {
        let queued = self.notices.try_send(notice).is_ok();
        if !queued {
            self.counters
                .notices_dropped
                .fetch_add(1, Ordering::Relaxed);
        }
        queued
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // Every critical section leaves the state whole before it can panic.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counters.
    pub fn counters(&self) -> &VoiceCounters {
        &self.counters
    }

    /// Follows call ownership.
    pub fn subscribe(&self) -> watch::Receiver<OwnershipMap> {
        self.ownership.subscribe()
    }

    /// Call ownership of `session` now.
    pub fn ownership(&self, session: SessionId) -> CallOwnership {
        self.ownership
            .borrow()
            .get(&session)
            .copied()
            .unwrap_or_default()
    }

    /// Follows the call status.
    pub fn subscribe_call(&self) -> watch::Receiver<CallStatus> {
        self.call.subscribe()
    }

    /// The call status now.
    pub fn call_status(&self) -> CallStatus {
        self.call.borrow().clone()
    }

    /// The call status `st` describes.
    fn status_of(st: &State) -> CallStatus {
        if let Some(owner) = st.held {
            let media = if st.media_owner == Some(owner) {
                st.media.clone()
            } else {
                // The engine has said nothing of it yet.
                let mut media = CallMedia::default();
                if st.videos.shares() {
                    media.screen = ScreenShareState::Starting;
                }
                if st.sounds.shares_music() {
                    media.music = SoundShareState::Starting;
                }
                media
            };
            return CallStatus::Held {
                owner,
                media,
                moved: st.held_moved,
            };
        }
        st.sessions
            .iter()
            .find_map(|(id, s)| {
                s.outstanding
                    .filter(|o| o.attempt == st.attempt)
                    .map(|o| CallStatus::Joining {
                        session: *id,
                        channel: o.channel,
                        moved: o.moved,
                        resumes: Resumes {
                            screen: st.videos.back && st.videos.shares(),
                            music: st.sounds.resumes_music(),
                        },
                    })
            })
            .unwrap_or_default()
    }

    /// Releases the state lock, then publishes the ownership map and the
    /// call status if they changed. A value built under a later lock always
    /// wins, whatever order the publishes run in.
    fn release(&self, mut st: MutexGuard<'_, State>) {
        let timer = Self::earliest(&st);
        if timer != st.timer {
            st.timer = timer;
            self.timers.notify_one();
        }
        let status = Self::status_of(&st);
        let status_changed = status != st.status;
        let changed = std::mem::take(&mut st.changed);
        if !changed && !status_changed {
            return;
        }
        st.generation = st.generation.wrapping_add(1);
        let generation = st.generation;
        let map: Option<OwnershipMap> = changed.then(|| {
            st.sessions
                .iter()
                .map(|(id, s)| (*id, s.ownership))
                .collect()
        });
        if status_changed {
            st.status = status.clone();
        }
        drop(st);
        if status_changed {
            self.call.send_if_modified(|c| {
                // As the ownership map below.
                if generation <= self.call_published.load(Ordering::Relaxed) {
                    return false;
                }
                self.call_published.store(generation, Ordering::Relaxed);
                let changed = *c != status;
                *c = status;
                changed
            });
        }
        let Some(map) = map else {
            return;
        };
        self.ownership.send_if_modified(|m| {
            // Runs under the watch's lock, so this check and store are one
            // step for every publisher.
            if generation <= self.published.load(Ordering::Relaxed) {
                return false;
            }
            self.published.store(generation, Ordering::Relaxed);
            let changed = *m != map;
            *m = map;
            changed
        });
    }

    /// Hands `d` to the engine, after any directives it refused before.
    ///
    /// A call signal that cannot be handed over is owed to its call and
    /// rebuilt by a resync from core: asked for at once, except when the
    /// signal is itself a resync, which is asked for again only on a later
    /// core signal, an accepted directive or the retry timer, so a busy
    /// engine and core never trade resyncs in a loop (G-205). Any other
    /// directive is kept, in order, and handed over first next time
    /// (`pending`); a `Disconnect` replaces a kept `Connect` or `Resumed`
    /// of the same call.
    fn submit(&self, st: &mut State, d: VoiceDirective) {
        if st.closed {
            return;
        }
        let signal = match &d {
            VoiceDirective::Signal { owner, event } => Some((
                *owner,
                matches!(
                    event,
                    VoiceInboundEvent::Offer(_) | VoiceInboundEvent::Resync { lost: true, .. }
                ),
                matches!(event, VoiceInboundEvent::Resync { .. }),
            )),
            _ => None,
        };
        let resync = signal.is_some_and(|(_, _, resync)| resync);
        if self.flush_pending(st) {
            let kept = signal.is_none().then(|| d.clone());
            if self.engine.submit(d).is_ok() {
                if !resync {
                    self.ask_resync(st);
                }
                return;
            }
            self.counters.engine_busy.fetch_add(1, Ordering::Relaxed);
            if let Some(d) = kept {
                self.keep(st, d);
                return;
            }
        } else if signal.is_none() {
            self.keep(st, d);
            return;
        }
        let Some((owner, lost, _)) = signal else {
            return;
        };
        self.owe_resync(st, owner, lost, resync);
    }

    /// Hands the kept directives to the engine in order. Returns whether
    /// none is left.
    fn flush_pending(&self, st: &mut State) -> bool {
        if st.closed {
            return true;
        }
        while let Some(d) = st.pending.pop_front() {
            if self.engine.submit(d.clone()).is_err() {
                st.pending.push_front(d);
                return false;
            }
        }
        true
    }

    /// Keeps a directive the engine could not take, to hand over before
    /// anything else. A `Resumed`, token, bit rate, mute, deafen, video
    /// limit, camera, shared screen, whether that is watched, or peer volume
    /// replaces the kept one of the same call (and peer); the call's saved
    /// volumes replace every kept volume of it. A `Disconnect` drops
    /// all of those kept for its call, and with a kept `Connect` of its call
    /// it is dropped too: the engine never joined that call.
    fn keep(&self, st: &mut State, d: VoiceDirective) {
        match &d {
            VoiceDirective::Disconnect { owner, .. } => {
                let owner = *owner;
                let before = st.pending.len();
                st.pending.retain(
                    |p| !matches!(p, VoiceDirective::Connect { owner: o, .. } if *o == owner),
                );
                let never_joined = st.pending.len() != before;
                st.pending.retain(|p| match p {
                    VoiceDirective::Resumed { owner: o }
                    | VoiceDirective::RefreshToken { owner: o, .. }
                    | VoiceDirective::SetMicBitrate { owner: o, .. }
                    | VoiceDirective::SetMuted { owner: o, .. }
                    | VoiceDirective::SetDeafened { owner: o, .. }
                    | VoiceDirective::PinsChanged { owner: o, .. }
                    | VoiceDirective::SetVideoCap { owner: o, .. }
                    | VoiceDirective::SetCamera { owner: o, .. }
                    | VoiceDirective::ShareScreen { owner: o, .. }
                    | VoiceDirective::ScreenWatched { owner: o, .. }
                    | VoiceDirective::Hear { owner: o, .. }
                    | VoiceDirective::ShareSound { owner: o, .. }
                    | VoiceDirective::SetPeerVolumes { owner: o, .. }
                    | VoiceDirective::SetPeerVolume { owner: o, .. } => *o != owner,
                    _ => true,
                });
                if never_joined {
                    return;
                }
            }
            VoiceDirective::Resumed { owner } => {
                let owner = *owner;
                st.pending
                    .retain(|p| !matches!(p, VoiceDirective::Resumed { owner: o } if *o == owner));
            }
            VoiceDirective::RefreshToken { owner, .. } => {
                let owner = *owner;
                st.pending.retain(
                    |p| !matches!(p, VoiceDirective::RefreshToken { owner: o, .. } if *o == owner),
                );
            }
            VoiceDirective::SetMicBitrate { owner, .. } => {
                let owner = *owner;
                st.pending.retain(
                    |p| !matches!(p, VoiceDirective::SetMicBitrate { owner: o, .. } if *o == owner),
                );
            }
            VoiceDirective::SetMuted { owner, .. } => {
                let owner = *owner;
                st.pending.retain(
                    |p| !matches!(p, VoiceDirective::SetMuted { owner: o, .. } if *o == owner),
                );
            }
            VoiceDirective::SetDeafened { owner, .. } => {
                let owner = *owner;
                st.pending.retain(
                    |p| !matches!(p, VoiceDirective::SetDeafened { owner: o, .. } if *o == owner),
                );
            }
            VoiceDirective::SetVideoCap { owner, .. } => {
                let owner = *owner;
                st.pending.retain(
                    |p| !matches!(p, VoiceDirective::SetVideoCap { owner: o, .. } if *o == owner),
                );
            }
            VoiceDirective::SetCamera { owner, .. } => {
                let owner = *owner;
                st.pending.retain(
                    |p| !matches!(p, VoiceDirective::SetCamera { owner: o, .. } if *o == owner),
                );
            }
            VoiceDirective::ShareScreen { owner, .. } => {
                let owner = *owner;
                st.pending.retain(
                    |p| !matches!(p, VoiceDirective::ShareScreen { owner: o, .. } if *o == owner),
                );
            }
            VoiceDirective::ScreenWatched { owner, .. } => {
                let owner = *owner;
                st.pending.retain(
                    |p| !matches!(p, VoiceDirective::ScreenWatched { owner: o, .. } if *o == owner),
                );
            }
            VoiceDirective::Hear { owner, .. } => {
                let owner = *owner;
                st.pending
                    .retain(|p| !matches!(p, VoiceDirective::Hear { owner: o, .. } if *o == owner));
            }
            VoiceDirective::ShareSound { owner, sound, .. } => {
                let (owner, sound) = (*owner, *sound);
                st.pending.retain(|p| {
                    !matches!(p, VoiceDirective::ShareSound { owner: o, sound: s, .. }
                        if *o == owner && *s == sound)
                });
            }
            VoiceDirective::SetPeerVolumes { owner, .. } => {
                let owner = *owner;
                st.pending.retain(|p| {
                    !matches!(p, VoiceDirective::SetPeerVolumes { owner: o, .. }
                        | VoiceDirective::SetPeerVolume { owner: o, .. } if *o == owner)
                });
            }
            VoiceDirective::PinsChanged { owner, user } => {
                let (owner, user) = (*owner, *user);
                st.pending.retain(|p| {
                    !matches!(p, VoiceDirective::PinsChanged { owner: o, user: u }
                        if *o == owner && *u == user)
                });
            }
            VoiceDirective::SetPeerVolume { owner, user, .. } => {
                let (owner, user) = (*owner, *user);
                st.pending.retain(|p| {
                    !matches!(p, VoiceDirective::SetPeerVolume { owner: o, user: u, .. }
                        if *o == owner && *u == user)
                });
            }
            _ => {}
        }
        st.pending.push_back(d);
        self.retry.notify_one();
    }

    /// Records call signals of `owner`'s call that were not handed over;
    /// asks for a resync unless the signal was itself one.
    fn owe_resync(&self, st: &mut State, owner: VoiceOwner, lost: bool, resync: bool) {
        if st.held != Some(owner) {
            return;
        }
        match &mut st.resync {
            Some(o) if o.owner == owner => {
                o.lost |= lost;
                // The resync that was asked for is spent when it is the one
                // refused; a signal refused before it comes is covered by it
                // (core built it after applying that signal).
                o.asked &= !resync;
            }
            _ => {
                st.resync = Some(OwedResync {
                    owner,
                    lost,
                    asked: false,
                });
            }
        }
        if resync {
            self.retry.notify_one();
        } else {
            self.ask_resync(st);
        }
    }

    /// Asks the held call's session for a resync when one is owed, not yet
    /// asked for, and no kept directive waits before it. An owed resync of
    /// a call no longer held is dropped. A full command queue leaves it to
    /// the next chance.
    fn ask_resync(&self, st: &mut State) {
        if !st.pending.is_empty() {
            return;
        }
        let Some(owed) = st.resync.as_mut().filter(|o| !o.asked) else {
            return;
        };
        if st.held != Some(owed.owner) {
            st.resync = None;
            return;
        }
        owed.asked = st
            .sessions
            .get(&owed.owner.session_id)
            .is_some_and(|s| s.gate_open && s.handle.command(SessionCommand::VoiceResync).is_ok());
        if owed.asked {
            self.counters.resyncs_asked.fetch_add(1, Ordering::Relaxed);
        } else {
            self.retry.notify_one();
        }
    }

    /// Before the engine is closed: drops what is kept for it, and nothing
    /// more is handed to it.
    pub fn close_engine(&self) {
        let mut st = self.lock();
        st.closed = true;
        st.pending.clear();
        st.resync = None;
    }

    /// Waits until something the engine refused is owed.
    pub async fn retry_wanted(&self) {
        self.retry.notified().await;
    }

    /// Resolves when [`VoiceOrchestrator::next_timer`] changed.
    pub async fn timers_changed(&self) {
        self.timers.notified().await;
    }

    /// When [`VoiceOrchestrator::run_timers`] is due next: a held-back
    /// own-state frame, a token refresh, a lost call to join again, or a
    /// join nobody answered.
    pub fn next_timer(&self) -> Option<Instant> {
        Self::earliest(&self.lock())
    }

    fn earliest(st: &State) -> Option<Instant> {
        let joins = st
            .sessions
            .values()
            .filter_map(|s| s.outstanding.map(|o| o.answer_by));
        st.self_due
            .into_iter()
            .chain(st.refresh.map(|r| r.due))
            .chain(st.lost)
            .chain(joins)
            .min()
    }

    /// Does what is due now.
    pub fn run_timers(&self) {
        let now = Instant::now();
        let mut st = self.lock();
        if st.self_due.is_some_and(|at| at <= now) {
            // The latest mute and deafen, not every change.
            st.self_due = None;
            if let Some(owner) = st.held {
                self.sync_self(&mut st, owner);
            }
        }
        if st.refresh.is_some_and(|r| r.due <= now) {
            Self::send_refresh(&mut st, now);
        }
        if st.lost.is_some_and(|at| at <= now) {
            self.rejoin_lost(&mut st);
        }
        let unanswered: Vec<SessionId> = st
            .sessions
            .iter()
            .filter(|(_, s)| s.outstanding.is_some_and(|o| o.answer_by <= now))
            .map(|(id, _)| *id)
            .collect();
        for session in unanswered {
            self.join_unanswered(&mut st, session);
        }
        self.release(st);
    }

    /// Asks the server for a fresh token for the held call.
    fn send_refresh(st: &mut State, now: Instant) {
        let sent = st
            .held
            .and_then(|owner| st.sessions.get_mut(&owner.session_id))
            .map(|s| {
                let frame = VoiceFrame::RefreshToken(VoiceTokenRefresh {});
                let sent = s.command(None, SessionCommand::VoiceFrame(frame)).is_ok();
                if sent {
                    s.refreshed_at = Some(now);
                }
                sent
            });
        st.refresh = match sent {
            Some(true) => Some(Refresh {
                // No answer by then (a refresh written to no socket, or
                // refused): asked again.
                due: now + REFRESH_GAP,
                awaited: true,
            }),
            Some(false) => Some(Refresh {
                due: now + REFRESH_BUSY,
                awaited: false,
            }),
            None => None,
        };
    }

    /// Brings the held call's refresh forward: the socket was away, so the
    /// token may be old. Never sooner than the server takes one.
    fn refresh_soon(st: &mut State, owner: VoiceOwner) {
        let now = Instant::now();
        let due = st
            .sessions
            .get(&owner.session_id)
            .and_then(|s| s.refreshed_at)
            .map_or(now, |at| now.max(at + REFRESH_GAP));
        if let Some(r) = st.refresh.as_mut() {
            r.due = r.due.min(due);
        }
    }

    /// The outstanding join of `session` got no answer in time. Out of a
    /// held call that call goes on; any other join is left on the server,
    /// which may have taken it.
    fn join_unanswered(&self, st: &mut State, session: SessionId) {
        let holds = st.held.is_some_and(|o| o.session_id == session);
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        let Some(out) = s.outstanding.take() else {
            return;
        };
        if !holds || out.leave_on_refusal {
            Self::queue_leave(s, None, None);
        }
        self.notify_user(Self::refusal(session, out, None));
    }

    /// What the user is told about a join that did not go through.
    fn refusal(session: SessionId, out: Outstanding, code: Option<WsErrorCode>) -> VoiceNotice {
        match out.why {
            JoinWhy::Lost => VoiceNotice::Disconnected {
                session,
                channel: out.channel,
                end: code.map_or(CallEnd::Unsaid, CallEnd::Refused),
            },
            JoinWhy::User | JoinWhy::Moved => VoiceNotice::JoinRefused {
                session,
                channel: out.channel,
                code,
            },
        }
    }

    /// Hands the kept directives to the engine and asks for an owed
    /// resync. Returns whether something is still owed, a resync already
    /// asked for included (the caller tries again later, backing off, so
    /// a resync the engine keeps refusing is asked for at a falling rate).
    pub fn retry_owed(&self) -> bool {
        let mut st = self.lock();
        if st.closed {
            return false;
        }
        let flushed = self.flush_pending(&mut st);
        if flushed {
            self.ask_resync(&mut st);
        }
        let owed = !flushed || st.resync.is_some();
        self.release(st);
        owed
    }

    /// Registers a session (gate open). `auth_identity` is the identity
    /// public key the session sends in `auth`, if any; `volumes` the saved
    /// ones of its server.
    pub fn register(
        &self,
        session: SessionId,
        handle: SessionHandle,
        auth_identity: Option<String>,
        volumes: ServerVolumes,
    ) {
        let mut st = self.lock();
        st.sessions.insert(
            session,
            SessionVoice {
                handle,
                gate_open: true,
                me: None,
                outstanding: None,
                cut: None,
                ownership: CallOwnership::None,
                leave_on_teardown: false,
                server_left: None,
                forbidden_at: None,
                leave_unsent: false,
                security: None,
                own_safety: None,
                told_keys: BTreeSet::new(),
                auth_identity: auth_identity.filter(|k| Auth::identity_key_is_valid(k)),
                volumes,
                stays: VecDeque::new(),
                spare: None,
                resumed_at: None,
                refreshed_at: None,
                video_cap: 0,
                watching: Arc::default(),
            },
        );
        st.changed = true;
        self.release(st);
    }

    /// Sets the E2EE identity and pins of `session` (after `auth_ok`, once
    /// the identity key is loaded). Calls joined from then on use it. The key
    /// is parsed here (outside the lock), so a corrupt keychain entry is
    /// refused before any `voice_join`.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::VoiceIdentity`].
    pub fn set_security(
        &self,
        session: SessionId,
        security: CallSecurity,
    ) -> Result<(), ClientError> {
        let public = IdentityKey::from_pkcs8(security.identity.expose_pkcs8())
            .map_err(|_| ClientError::VoiceIdentity)?;
        let own_safety = Arc::from(public.public().safety_number().as_str());
        let public = public.public().to_base64();
        let mut st = self.lock();
        let s = st
            .sessions
            .get_mut(&session)
            .ok_or(ClientError::NoSession)?;
        let other_key = s.auth_identity.as_ref().is_some_and(|k| *k != public);
        let other_user = s.me.is_some_and(|me| me != security.me);
        if other_key || other_user {
            return Err(ClientError::VoiceIdentity);
        }
        s.security = Some(security);
        s.own_safety = Some(own_safety);
        Ok(())
    }

    /// The peer pins `session`'s calls use; `None` until its security is
    /// set.
    pub(crate) fn pins(&self, session: SessionId) -> Option<Arc<dyn PinBook>> {
        let st = self.lock();
        let security = st.sessions.get(&session)?.security.as_ref()?;
        Some(Arc::clone(&security.pins))
    }

    /// The key `user` has in the call held on `session`, if it was checked.
    pub(crate) fn key_in_call(&self, session: SessionId, user: UserId) -> Option<Arc<str>> {
        let st = self.lock();
        let owner = st.held.filter(|o| o.session_id == session)?;
        // The media of a call before this one says nothing about it.
        (st.media_owner == Some(owner)).then_some(())?;
        st.media.peers.get(&user)?.key.clone()
    }

    /// The pins of `user` changed: a call held on `session` checks them
    /// again.
    pub(crate) fn pins_changed(&self, session: SessionId, user: UserId) {
        let mut st = self.lock();
        if let Some(owner) = st.held.filter(|o| o.session_id == session) {
            self.submit(&mut st, VoiceDirective::PinsChanged { owner, user });
        }
        self.release(st);
    }

    /// Mutes or unmutes the microphone: the held call at once, and every
    /// later call from its start.
    pub fn set_muted(&self, muted: bool) {
        let mut st = self.lock();
        st.muted = muted;
        if let Some(owner) = st.held {
            self.push_audio(&mut st, owner);
            self.sync_self(&mut st, owner);
        }
        self.release(st);
    }

    /// Deafens or undeafens: the held call at once, and every later call
    /// from its start.
    pub fn set_deafened(&self, deafened: bool) {
        let mut st = self.lock();
        st.deafened = deafened;
        if let Some(owner) = st.held {
            self.push_audio(&mut st, owner);
            self.sync_self(&mut st, owner);
        }
        self.release(st);
    }

    /// Tells the server whose shared screens the user watches in the held
    /// call, all of them each time; at most as many as it takes. Without a
    /// call, and with every new one, nobody is watched.
    pub fn set_watching(&self, mut users: Vec<UserId>) {
        users.sort_unstable();
        users.dedup();
        users.truncate(MAX_WATCHED);
        let mut st = self.lock();
        if let Some(owner) = st.held {
            st.watching = users;
            self.sync_self(&mut st, owner);
            self.sync_heard(&mut st, owner);
        }
        self.release(st);
    }

    /// The mute and deafen the engine applies: the user's own, or a
    /// moderator's while one holds (the mic never opens on a lift unless the
    /// user's own mute is off).
    fn effective_audio(st: &State) -> (bool, bool) {
        let row = st.own_row.unwrap_or_default();
        (
            st.muted || row.server_muted,
            st.deafened || row.server_deafened,
        )
    }

    /// Hands the engine the held call's mute and deafen where they changed.
    fn push_audio(&self, st: &mut State, owner: VoiceOwner) {
        let (muted, deafened) = Self::effective_audio(st);
        if st.engine_audio.0 != muted {
            st.engine_audio.0 = muted;
            self.submit(st, VoiceDirective::SetMuted { owner, muted });
        }
        if st.engine_audio.1 != deafened {
            st.engine_audio.1 = deafened;
            self.submit(st, VoiceDirective::SetDeafened { owner, deafened });
        }
    }

    /// Writes the user's own mute or deafen on the held call's session.
    /// Returns whether it was queued; one the command queue has no room
    /// for is counted and left for the next restate.
    fn send_self_frame(&self, st: &State, owner: VoiceOwner, frame: VoiceFrame) -> bool {
        let sent = st
            .sessions
            .get(&owner.session_id)
            .is_some_and(|s| s.command(None, SessionCommand::VoiceFrame(frame)).is_ok());
        if !sent {
            self.counters.frames_dropped.fetch_add(1, Ordering::Relaxed);
        }
        sent
    }

    /// Brings the server's row for this user in line with the user's own
    /// mute and deafen, mute first, and with the camera and screen the engine
    /// sends, where what the server has (the last
    /// frame queued, else its row, else a fresh row: unmuted, undeafened)
    /// differs. A moderator's mute or deafen is not the user's to restate:
    /// the server refuses the lift, and a frame would turn the moderator's
    /// into the user's own (the current client's `muteFrame`). A frame over
    /// the server's budget waits for it; the latest value goes then.
    fn sync_self(&self, st: &mut State, owner: VoiceOwner) {
        let now = Instant::now();
        let row = st.own_row.unwrap_or_default();
        let mut due: Option<Instant> = None;
        if !row.server_muted && st.told.muted.unwrap_or(row.muted) != st.muted {
            match st.mute_budget.check(now) {
                Ok(()) => {
                    let muted = st.muted;
                    if self.send_self_frame(st, owner, VoiceFrame::Mute(VoiceMute { muted })) {
                        st.told.muted = Some(muted);
                        st.mute_budget.spend(now);
                    }
                }
                Err(at) => due = Some(at),
            }
        }
        if !row.server_deafened && st.told.deafened.unwrap_or(row.deafened) != st.deafened {
            match st.deafen_budget.check(now) {
                Ok(()) => {
                    let deafened = st.deafened;
                    if self.send_self_frame(st, owner, VoiceFrame::Deafen(VoiceDeafen { deafened }))
                    {
                        st.told.deafened = Some(deafened);
                        st.deafen_budget.spend(now);
                    }
                }
                Err(at) => due = Some(due.map_or(at, |d| d.min(at))),
            }
        }
        if let Some(at) = self.sync_videos(st, owner, now) {
            due = Some(due.map_or(at, |d| d.min(at)));
        }
        let watching = (st.watching.clone(), st.sounds.listening());
        if st.told.watching.as_ref() != Some(&watching) {
            match st.watch_budget.check(now) {
                Ok(()) => {
                    let watch = VoiceWatch {
                        user_ids: watching.0.clone(),
                        music_id: watching.1,
                    };
                    if self.send_self_frame(st, owner, VoiceFrame::Watch(watch)) {
                        st.told.watching = Some(watching);
                        st.watch_budget.spend(now);
                    }
                }
                Err(at) => due = Some(due.map_or(at, |d| d.min(at))),
            }
        }
        st.self_due = due;
    }

    /// Records the server's row for this user when `row` is it, in the
    /// held call `owner`. A moderator's mute or deafen reaches the engine.
    /// A lift also clears the row's own fields, so what the server was told
    /// before no longer counts (the current client's
    /// `enforceModeratorAudioState`). The caller then has the row put right
    /// ([`Self::sync_self`]).
    fn note_own_row(
        &self,
        st: &mut State,
        session: SessionId,
        owner: VoiceOwner,
        row: &VoiceStateRow,
    ) {
        let me = st.sessions.get(&session).and_then(|s| s.me);
        if me != Some(row.user_id) || row.channel_id != owner.channel {
            return;
        }
        let before = st.own_row.unwrap_or_default();
        let now = OwnRow::of(row);
        st.own_row = Some(now);
        let lifted = (before.server_muted && !now.server_muted)
            || (before.server_deafened && !now.server_deafened);
        self.push_audio(st, owner);
        if lifted {
            st.told.muted = None;
            st.told.deafened = None;
            st.videos.trust_row();
        }
    }

    /// Changes how `user` plays on `session`'s server: the held
    /// call at once when it is that session's, and every later call on that
    /// server from its start.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`].
    pub fn set_peer_sound(
        &self,
        session: SessionId,
        user: UserId,
        change: impl FnOnce(PeerSound) -> PeerSound,
    ) -> Result<(), ClientError> {
        let mut st = self.lock();
        let s = st
            .sessions
            .get_mut(&session)
            .filter(|s| s.gate_open)
            .ok_or(ClientError::NoSession)?;
        let sound = change(s.volumes.get(user));
        s.volumes.set(user, sound);
        if let Some(owner) = st.held.filter(|o| o.session_id == session) {
            self.submit(
                &mut st,
                VoiceDirective::SetPeerVolume {
                    owner,
                    user,
                    volume: sound.heard(),
                },
            );
        }
        self.release(st);
        Ok(())
    }

    /// How `user` plays on `session`'s server.
    pub fn peer_sound(&self, session: SessionId, user: UserId) -> PeerSound {
        let volumes = self
            .lock()
            .sessions
            .get(&session)
            .map(|s| s.volumes.clone());
        volumes.map_or(PeerSound::DEFAULT, |v| v.get(user))
    }

    /// Hands the user's mute, deafen and peer volumes to the engine for
    /// `owner`'s call, right after its `Connect`: the engine starts every
    /// call muted and deafened, at full volume, until it has them.
    fn send_controls(&self, st: &mut State, owner: VoiceOwner) {
        let (muted, deafened) = Self::effective_audio(st);
        st.engine_audio = (muted, deafened);
        self.submit(st, VoiceDirective::SetMuted { owner, muted });
        self.submit(st, VoiceDirective::SetDeafened { owner, deafened });
        let session = st.sessions.get(&owner.session_id);
        let bps = session.map_or(0, |s| s.video_cap);
        if bps != 0 {
            self.submit(st, VoiceDirective::SetVideoCap { owner, bps });
        }
        self.start_videos(st, owner);
        self.start_sounds(st, owner);
        self.send_volumes(st, owner);
    }

    fn send_volumes(&self, st: &mut State, owner: VoiceOwner) {
        let session = st.sessions.get(&owner.session_id);
        let volumes = session.map(|s| s.volumes.all()).filter(|v| !v.is_empty());
        if let Some(volumes) = volumes {
            self.submit(st, VoiceDirective::SetPeerVolumes { owner, volumes });
        }
    }

    /// The saved volumes grew beside this orchestrator (an import): the held
    /// call plays at them at once.
    pub fn volumes_imported(&self) {
        let mut st = self.lock();
        if let Some(owner) = st.held {
            self.send_volumes(&mut st, owner);
            self.sync_heard(&mut st, owner);
        }
        self.release(st);
    }

    /// Joins `channel` on `session` for the user, with the channel's
    /// password when they typed one. A call held anywhere goes on until the
    /// server grants the new one; a newer join replaces an outstanding one.
    /// Joining the channel of the held call does nothing.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`], [`ClientError::VoiceNotReady`] or
    /// [`ClientError::Busy`].
    pub fn join(
        &self,
        session: SessionId,
        channel: ChannelId,
        password: Option<SecretString>,
    ) -> Result<RequestId, ClientError> {
        let mut st = self.lock();
        let Some(s) = st.sessions.get(&session).filter(|s| s.gate_open) else {
            return Err(ClientError::NoSession);
        };
        if s.security.is_none() {
            return Err(ClientError::VoiceNotReady);
        }
        let waiting = st.sessions.values().any(|s| s.outstanding.is_some());
        if let Some(owner) = st
            .held
            .filter(|o| o.session_id == session && o.channel == channel && !waiting)
        {
            return Ok(owner.request_id);
        }
        // A second click while the first still waits: the server would
        // refuse the second join.
        if let Some(out) = s
            .outstanding
            .filter(|o| o.channel == channel && o.why == JoinWhy::User && password.is_none())
        {
            return Ok(out.request);
        }
        let handle = s.handle.clone();
        // Room for every command this join queues on the session (a pending
        // leave, then the join) is reserved before anything changes, so
        // `Busy` leaves the attempt and the outstanding join as they were.
        let mut room = handle.reserve(1 + usize::from(s.leave_unsent))?;
        let why = JoinWhy::User;
        let result = Self::send_join(&mut st, session, channel, why, password, &mut room);
        self.release(st);
        result
    }

    /// Sends `voice_join` for a new attempt and makes it the outstanding
    /// join of `session`. `room` was reserved on the session for the join
    /// and a pending leave; the attempt changes only once both are queued.
    fn send_join(
        st: &mut State,
        session: SessionId,
        channel: ChannelId,
        why: JoinWhy,
        password: Option<SecretString>,
        room: &mut CommandRoom<'_>,
    ) -> Result<RequestId, ClientError> {
        let request = new_request_id();
        let s = st
            .sessions
            .get_mut(&session)
            .ok_or(ClientError::NoSession)?;
        // A pending leave goes first, or the join would be left by it.
        if s.leave_unsent && !Self::queue_leave(s, None, Some(&mut *room)) {
            return Err(ClientError::Busy);
        }
        room.send(SessionCommand::VoiceJoin {
            request,
            channel,
            // The server's block after a kick or a move refuses only joins
            // the user did not ask for.
            user_initiated: why == JoinWhy::User,
            password,
        })?;
        // A join supersedes a rejoin any session still expected, and the
        // join another one still waits for (whose token is then stray).
        let mut leave_on_refusal = false;
        for (id, s) in &mut st.sessions {
            s.server_left = None;
            let replaced = s.outstanding.take();
            leave_on_refusal |= *id == session && replaced.is_some_and(|o| o.leave_on_refusal);
        }
        st.attempt = st.attempt.next();
        let attempt = st.attempt;
        st.videos.joining(why == JoinWhy::Lost);
        st.sounds.joining(why == JoinWhy::Lost);
        if let Some(s) = st.sessions.get_mut(&session) {
            s.note_stay(request, channel);
            s.outstanding = Some(Outstanding {
                request,
                channel,
                attempt,
                moved: false,
                why,
                answer_by: Instant::now() + JOIN_ANSWER_WAIT,
                leave_on_refusal,
            });
        }
        Ok(request)
    }

    /// Ends a held call the server no longer has (restart, move, a
    /// connection away too long) and joins `channel` again with one ordinary
    /// `voice_join`, without a `voice_leave`; not while the user is on the
    /// way to another call. Returns whether the join went out.
    fn rejoin(
        &self,
        st: &mut State,
        session: SessionId,
        owner: Option<VoiceOwner>,
        channel: ChannelId,
        why: JoinWhy,
    ) -> bool {
        // The server's move of a user on the way within it replaces that
        // join; nothing else does.
        let on_the_way = (st.sessions.iter())
            .any(|(id, s)| s.outstanding.is_some() && (*id != session || why == JoinWhy::Lost));
        if on_the_way {
            if let Some(owner) = owner {
                let reason = DisconnectReason::ConnectionLost;
                self.end_by_server(st, session, owner, reason, CallOwnership::None);
            }
            return false;
        }
        if let Some(owner) = owner {
            let camera = st.media_owner == Some(owner) && st.media.camera != CameraState::Off;
            st.videos.lost(why == JoinWhy::Lost, camera);
            st.sounds.lost(why == JoinWhy::Lost);
            let reason = match why {
                JoinWhy::Lost => DisconnectReason::ConnectionLost,
                JoinWhy::User | JoinWhy::Moved => DisconnectReason::Other(Arc::from("moved")),
            };
            self.end_by_server(st, session, owner, reason, CallOwnership::None);
        }
        let Some(s) = st.sessions.get(&session) else {
            return false;
        };
        let handle = s.handle.clone();
        // Without the call's identity no token could be used.
        let sent = s.security.is_some()
            && handle
                .reserve(1 + usize::from(s.leave_unsent))
                .is_ok_and(|mut room| {
                    Self::send_join(st, session, channel, why, None, &mut room).is_ok()
                });
        if !sent {
            self.notify_user(VoiceNotice::Disconnected {
                session,
                channel,
                end: CallEnd::Unsaid,
            });
        }
        sent
    }

    /// The server switched the held call `owner` to the channel of `join`, and
    /// its token went with the connection: joins that channel anew, after a
    /// leave, or the server would refuse it as joined already.
    fn finish_switch(&self, st: &mut State, owner: VoiceOwner, join: Outstanding) {
        let (session, channel) = (owner.session_id, join.channel);
        self.end_by_server(
            st,
            session,
            owner,
            DisconnectReason::UserLeft,
            CallOwnership::None,
        );
        let Some(handle) = st.sessions.get(&session).map(|s| s.handle.clone()) else {
            return;
        };
        let sent = handle.reserve(2).is_ok_and(|mut room| {
            if let Some(s) = st.sessions.get_mut(&session) {
                // Its `voice_leave` may trail the new token.
                s.note_stay(join.request, channel);
                s.answered_up_to(s.stays.len() - 1);
                Self::queue_leave(s, None, Some(&mut room));
            }
            Self::send_join(st, session, channel, join.why, None, &mut room).is_ok()
        });
        if !sent {
            if let Some(s) = st.sessions.get_mut(&session) {
                Self::queue_leave(s, None, None);
            }
            self.notify_user(Self::refusal(session, join, None));
        }
    }

    /// Nothing but the connection ended the held call: joins it again.
    fn rejoin_lost(&self, st: &mut State) {
        st.lost = None;
        let Some(owner) = st.held else { return };
        let (session, channel) = (owner.session_id, owner.channel);
        let sent = self.rejoin(st, session, Some(owner), channel, JoinWhy::Lost);
        // A kick or a move told only now is about this call.
        if sent && let Some(s) = st.sessions.get_mut(&session) {
            s.server_left = Some((channel, Instant::now()));
        }
    }

    /// The connection is back after `away`. Returns the held call `held`,
    /// unless that was too long: then it is over. The `voice_leave` is for a
    /// server that still lists this client; the others ignore it.
    fn keep_after(
        &self,
        st: &mut State,
        held: Option<VoiceOwner>,
        away: Duration,
    ) -> Option<VoiceOwner> {
        let owner = held?;
        if away <= REJOIN_WITHIN {
            return Some(owner);
        }
        self.notify_user(VoiceNotice::EndedWhileAway {
            session: owner.session_id,
            channel: owner.channel,
        });
        let _ = self.end_held(st, owner, DisconnectReason::ConnectionLost, None);
        None
    }

    /// The held call is over here: tells the engine.
    fn drop_call(&self, st: &mut State, owner: VoiceOwner, reason: DisconnectReason) {
        st.held = None;
        st.resync = None;
        st.self_due = None;
        st.refresh = None;
        st.lost = None;
        self.submit(st, VoiceDirective::Disconnect { owner, reason });
    }

    /// The server ended the held call: tell the engine, never send
    /// `voice_leave`.
    fn end_by_server(
        &self,
        st: &mut State,
        session: SessionId,
        owner: VoiceOwner,
        reason: DisconnectReason,
        ownership: CallOwnership,
    ) {
        self.drop_call(st, owner, reason);
        if let Some(s) = st.sessions.get_mut(&session) {
            s.ownership = ownership;
        }
        st.changed = true;
    }

    /// Leaves the call of `session` if it is held here, and gives up a
    /// switch out of it. With a join still
    /// outstanding, the join is given up and `voice_leave` is sent too: the
    /// server may have joined already, and on a socket without a membership
    /// the leave does nothing. A call on another device is never left from
    /// here. Returns whether the `voice_leave` was written, when one was
    /// sent.
    pub fn leave(&self, session: SessionId) -> Option<oneshot::Receiver<LeaveOutcome>> {
        let mut st = self.lock();
        let gave_up = st
            .sessions
            .get_mut(&session)
            .and_then(|s| {
                s.server_left = None;
                s.outstanding.take()
            })
            .is_some();
        let rx = if let Some(owner) = st.held.filter(|o| o.session_id == session) {
            let (tx, rx) = oneshot::channel();
            let _ = self.end_held(&mut st, owner, DisconnectReason::UserLeft, Some(tx));
            for s in st.sessions.values_mut() {
                if s.outstanding.take().is_some() {
                    Self::queue_leave(s, None, None);
                }
            }
            Some(rx)
        } else if gave_up {
            // A token for the given-up join is now stray.
            st.sessions.get_mut(&session).map(Self::send_leave)
        } else {
            None
        };
        self.release(st);
        rx
    }

    /// Leaves the held call if it is the one `join` asked for and the user
    /// is not on the way to another. Returns whether it was left.
    pub(crate) fn leave_joined_by(&self, join: RequestId) -> bool {
        let mut st = self.lock();
        let owner = st
            .held
            .filter(|o| o.request_id == join)
            .filter(|_| st.sessions.values().all(|s| s.outstanding.is_none()));
        if let Some(owner) = owner {
            let _ = self.end_held(&mut st, owner, DisconnectReason::UserLeft, None);
        }
        self.release(st);
        owner.is_some()
    }

    /// Queues `voice_leave` on the session. When the command queue is
    /// full the leave stays pending (`leave_unsent`) and the receiver gets
    /// no outcome.
    fn send_leave(s: &mut SessionVoice) -> oneshot::Receiver<LeaveOutcome> {
        let (reply, rx) = oneshot::channel();
        Self::queue_leave(s, Some(reply), None);
        rx
    }

    /// Queues `voice_leave` (in `room` when one was reserved on the
    /// session), answering `reply` when given; records whether it is still
    /// to be queued. Returns whether it was queued.
    fn queue_leave(
        s: &mut SessionVoice,
        reply: Option<oneshot::Sender<LeaveOutcome>>,
        room: Option<&mut CommandRoom<'_>>,
    ) -> bool {
        let reply = reply.unwrap_or_else(|| oneshot::channel().0);
        let queued = s
            .command(room, SessionCommand::VoiceLeave { reply })
            .is_ok();
        s.leave_unsent = !queued;
        s.spare = None;
        queued
    }

    /// Ends the held call: tells the engine and sends `voice_leave`
    /// (answering `leave` when given). Returns whether the leave command was
    /// queued.
    fn end_held(
        &self,
        st: &mut State,
        owner: VoiceOwner,
        reason: DisconnectReason,
        leave: Option<oneshot::Sender<LeaveOutcome>>,
    ) -> bool {
        self.drop_call(st, owner, reason);
        let mut queued = false;
        if let Some(s) = st.sessions.get_mut(&owner.session_id) {
            s.ownership = CallOwnership::None;
            queued = Self::queue_leave(s, leave, None);
        }
        st.changed = true;
        queued
    }

    /// Teardown step 1 for voice: closes the session's gate; from now on
    /// its signals are dropped.
    pub fn close_gate(&self, session: SessionId) {
        let mut st = self.lock();
        if let Some(s) = st.sessions.get_mut(&session) {
            s.gate_open = false;
            s.leave_on_teardown = s.outstanding.take().is_some();
        }
        self.release(st);
    }

    /// Teardown step 2: if the call is held on `session`, send
    /// `voice_leave` over the still-open socket and leave the room. A join
    /// still outstanding when the gate closed, or a leave still pending,
    /// gets a `voice_leave` too; one that cannot be queued answers no
    /// outcome, so the caller owes it.
    pub fn teardown(&self, session: SessionId) -> Option<oneshot::Receiver<LeaveOutcome>> {
        let mut st = self.lock();
        let rx = if let Some(owner) = st.held.filter(|o| o.session_id == session) {
            let (tx, rx) = oneshot::channel();
            let _ = self.end_held(&mut st, owner, DisconnectReason::SessionEnded, Some(tx));
            Some(rx)
        } else {
            st.sessions
                .get_mut(&session)
                .filter(|s| s.leave_on_teardown || s.leave_unsent)
                .map(|s| {
                    s.leave_on_teardown = false;
                    Self::send_leave(s)
                })
        };
        self.release(st);
        rx
    }

    /// Forgets a session after teardown.
    pub fn unregister(&self, session: SessionId) {
        let mut st = self.lock();
        st.sessions.remove(&session);
        st.changed = true;
        self.release(st);
    }

    /// Checks an engine output's owner. Returns `true` when it belongs to
    /// the current call; stale outputs are counted and dropped.
    pub fn accept_output(&self, output: &VoiceOutput) -> bool {
        let mut st = self.lock();
        let ok = st.held == Some(output.owner);
        if ok {
            Self::note_media(&mut st, output);
            match &output.kind {
                VoiceOutputKind::Device(report) if report.status != DeviceStatus::Working => {
                    self.notify_user(VoiceNotice::Device(*report));
                }
                VoiceOutputKind::Error(VoiceError::Microphone) => {
                    self.notify_user(VoiceNotice::MicrophoneNotSent);
                }
                VoiceOutputKind::Peer(peer) => self.tell_new_key(&mut st, output.owner, peer),
                VoiceOutputKind::Error(VoiceError::Camera(problem)) => {
                    self.notify_user(VoiceNotice::Camera(*problem));
                }
                VoiceOutputKind::Error(VoiceError::CameraKept { .. }) => {
                    self.notify_user(VoiceNotice::CameraKept);
                }
                VoiceOutputKind::Error(VoiceError::ScreenShare(problem)) => {
                    self.screen_runs(&mut st, false);
                    // The user knows what they pressed.
                    if *problem != ScreenShareProblem::Declined {
                        self.notify_user(VoiceNotice::ScreenShare(*problem));
                    }
                }
                VoiceOutputKind::Error(VoiceError::ScreenShareKept { picked, kept }) => {
                    self.share_kept(&mut st, output.owner, *picked, *kept);
                }
                VoiceOutputKind::ScreenShare(state) => {
                    if *state != ScreenShareState::Off {
                        self.screen_runs(&mut st, true);
                    }
                    self.sync_self(&mut st, output.owner);
                }
                VoiceOutputKind::Error(VoiceError::SoundShare(sound, problem)) => {
                    st.sounds.runs(*sound, false);
                    self.notify_user(VoiceNotice::SoundShare(*sound, *problem));
                }
                VoiceOutputKind::SoundShare(sound, state) if *state != SoundShareState::Off => {
                    st.sounds.runs(*sound, true);
                }
                VoiceOutputKind::Camera(_) => self.sync_self(&mut st, output.owner),
                VoiceOutputKind::State(EngineState::Disconnected(_)) => {
                    self.engine_gave_up(&mut st, output.owner);
                }
                _ => {}
            }
        }
        self.release(st);
        if !ok {
            self.counters.stale_outputs.fetch_add(1, Ordering::Relaxed);
        }
        ok
    }

    /// Tells the user once about a key of `peer` not seen before.
    fn tell_new_key(&self, st: &mut State, owner: VoiceOwner, peer: &PeerSecurity) {
        let Some(key) = peer
            .key
            .clone()
            .filter(|_| peer.trust == PeerTrust::NewDevice)
        else {
            return;
        };
        let session = owner.session_id;
        let user = peer.user;
        if let Some(s) = st.sessions.get_mut(&session)
            && !s.told_keys.contains(&(user, Arc::clone(&key)))
            && self.notify_user(VoiceNotice::PeerKeyChanged { session, user })
        {
            s.told_keys.insert((user, key));
        }
    }

    /// The engine ended the held call by itself: it is over here too, and
    /// left on the server, or this user would stay in the channel for the
    /// others without media, and maybe as the one who hands out its key.
    fn engine_gave_up(&self, st: &mut State, owner: VoiceOwner) {
        self.notify_user(VoiceNotice::Failed {
            session: owner.session_id,
            channel: owner.channel,
            error: st.media.error.clone().unwrap_or(VoiceError::Connect),
            was_connected: st.media.was_connected,
        });
        let switching = st
            .sessions
            .get_mut(&owner.session_id)
            .and_then(|s| s.outstanding.as_mut());
        if let Some(out) = switching {
            // A leave now would end what that join is granted.
            out.leave_on_refusal = true;
            let (session, reason) = (owner.session_id, DisconnectReason::ConnectionLost);
            self.end_by_server(st, session, owner, reason, CallOwnership::None);
        } else {
            let _ = self.end_held(st, owner, DisconnectReason::ConnectionLost, None);
        }
    }

    /// Records what an output of the held call says about its media.
    fn note_media(st: &mut State, output: &VoiceOutput) {
        let me = st.sessions.get(&output.owner.session_id).and_then(|s| s.me);
        Self::media_of(st, output.owner).note(&output.kind, me);
    }

    /// Remembers what the others watch, for a call held here now or soon.
    fn set_others_watching(
        &self,
        st: &mut State,
        session: SessionId,
        held_here: Option<VoiceOwner>,
        watching: Arc<[VoiceWatching]>,
    ) {
        match st.sessions.get_mut(&session) {
            Some(s) if s.watching != watching => s.watching = Arc::clone(&watching),
            _ => return,
        }
        if let Some(owner) = held_here {
            Self::media_of(st, owner).watching = watching;
            self.tell_watched(st, owner);
        }
    }

    /// What is known about the media of `owner`'s call; nothing of a call
    /// before it.
    fn media_of(st: &mut State, owner: VoiceOwner) -> &mut CallMedia {
        if st.media_owner != Some(owner) {
            st.media_owner = Some(owner);
            let session = st.sessions.get(&owner.session_id);
            st.media = CallMedia {
                own_safety: session.and_then(|s| s.own_safety.clone()),
                watching: session.map(|s| s.watching.clone()).unwrap_or_default(),
                ..CallMedia::default()
            };
        }
        &mut st.media
    }

    /// Sends a frame of the held call to its session. Dropped (and
    /// counted) when `output` is not for the held call, breaks the
    /// protocol's limits, or finds the session's command queue full; the
    /// engine heals a lost frame by announcing again after a resume.
    pub fn send_frame(&self, output: &VoiceOutput) {
        let VoiceOutputKind::Frame(sig) = &output.kind else {
            return;
        };
        let Some(frame) = wire_frame(sig) else {
            self.counters.frames_dropped.fetch_add(1, Ordering::Relaxed);
            return;
        };
        let st = self.lock();
        if st.held != Some(output.owner) {
            drop(st);
            self.counters.stale_outputs.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let sent = st
            .sessions
            .get(&output.owner.session_id)
            .is_some_and(|s| s.command(None, SessionCommand::VoiceFrame(frame)).is_ok());
        drop(st);
        if !sent {
            self.counters.frames_dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// One signal from `session`'s core, in order.
    pub fn on_signal(&self, session: SessionId, signal: VoiceSignal) {
        // Read before the state lock: no other lock is taken under it.
        let devices = matches!(
            signal,
            VoiceSignal::Token { .. } | VoiceSignal::JoinFailed { .. }
        )
        .then(|| self.devices.borrow().clone());
        let mut st = self.lock();
        if !st.sessions.get(&session).is_some_and(|s| s.gate_open) {
            self.counters.gated.fetch_add(1, Ordering::Relaxed);
            return;
        }
        if let VoiceSignal::Speaking { user, speaking } = signal {
            self.pass_speaking(&mut st, session, user, speaking);
            return;
        }
        if let Some(s) = st.sessions.get_mut(&session)
            && s.leave_unsent
        {
            Self::queue_leave(s, None, None);
        }
        // A resync is not a later event for the one it may answer.
        if self.flush_pending(&mut st) && !matches!(signal, VoiceSignal::Resync { .. }) {
            self.ask_resync(&mut st);
        }
        self.apply_signal(&mut st, session, signal, devices.unwrap_or_default());
        self.release(st);
    }

    /// Hands a peer's own ring to the engine, or drops it: it is repeated
    /// while lit, so it neither owes a resync nor asks for one that is owed.
    fn pass_speaking(
        &self,
        st: &mut State,
        session: SessionId,
        user: UserId,
        speaking: Option<bool>,
    ) {
        let Some(owner) = st.held.filter(|o| o.session_id == session && !st.closed) else {
            return;
        };
        let signal = VoiceDirective::Signal {
            owner,
            event: VoiceInboundEvent::Speaking { user, speaking },
        };
        if self.flush_pending(st) && self.engine.submit(signal).is_err() {
            self.counters.engine_busy.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn apply_signal(
        &self,
        st: &mut State,
        session: SessionId,
        signal: VoiceSignal,
        devices: DeviceSelection,
    ) {
        let held_here = st.held.filter(|o| o.session_id == session);
        match signal {
            VoiceSignal::Token {
                channel,
                request,
                url,
                direct_url: _,
                token,
                key_holder,
            } => self.on_token(
                st,
                session,
                TokenSignal {
                    channel,
                    request,
                    url,
                    token,
                    key_holder,
                },
                devices,
            ),
            VoiceSignal::Ready {
                me,
                roster,
                after_restart,
                complete,
                away,
            } => {
                let held_here = self.keep_after(st, held_here, away);
                if let Some(s) = st.sessions.get_mut(&session) {
                    s.server_left = None;
                    // A new socket: no older `voice_leave` comes any more.
                    s.stays.clear();
                    s.spare = None;
                }
                if let Some(owner) = held_here
                    && !after_restart
                    && !roster
                        .iter()
                        .any(|r| r.user_id == me && r.channel_id == owner.channel)
                {
                    if !complete {
                        // The entry that could not be read may be the
                        // user's own: the call goes on.
                        return;
                    }
                    let mine = roster.iter().find(|r| r.user_id == me);
                    let cut = mine.and_then(|row| st.take_cut(session, row.channel_id));
                    if let Some(join) = cut {
                        self.finish_switch(st, owner, join);
                        self.on_roster(st, session, Some(me), &roster, None, None);
                        return;
                    }
                    // The server no longer has the call.
                    let elsewhere = mine.is_some();
                    if elsewhere {
                        self.notify_user(VoiceNotice::Disconnected {
                            session,
                            channel: owner.channel,
                            end: CallEnd::OtherDevice,
                        });
                        self.end_by_server(
                            st,
                            session,
                            owner,
                            DisconnectReason::MovedToOtherDevice,
                            CallOwnership::None,
                        );
                    }
                    self.on_roster(st, session, Some(me), &roster, None, None);
                    if !elsewhere {
                        // Away longer than the server keeps a call.
                        self.rejoin(st, session, Some(owner), owner.channel, JoinWhy::Lost);
                    }
                    return;
                }
                self.on_roster(st, session, Some(me), &roster, held_here, None);
                if let Some(owner) = held_here {
                    Self::refresh_soon(st, owner);
                }
            }
            VoiceSignal::Resync {
                roster,
                announces,
                watching,
                lost,
            } => {
                self.set_others_watching(st, session, held_here, watching);
                let held_here = if lost {
                    self.after_lost_signals(st, session, &roster, held_here)
                } else {
                    held_here
                };
                self.on_roster(
                    st,
                    session,
                    None,
                    &roster,
                    held_here,
                    Some((&announces, lost)),
                );
            }
            VoiceSignal::Announce(a) => match held_here {
                Some(owner) => self.submit(
                    st,
                    VoiceDirective::Signal {
                        owner,
                        event: VoiceInboundEvent::Announce(peer_announce(&a)),
                    },
                ),
                None => {
                    self.counters.unheld_e2ee.fetch_add(1, Ordering::Relaxed);
                }
            },
            VoiceSignal::Offer(o) => match held_here {
                Some(owner) => self.submit(
                    st,
                    VoiceDirective::Signal {
                        owner,
                        event: VoiceInboundEvent::Offer(PeerOffer {
                            from: o.from_user_id,
                            encrypted_key: o.encrypted_key.into(),
                            iv: o.iv.into(),
                        }),
                    },
                ),
                None => {
                    self.counters.unheld_e2ee.fetch_add(1, Ordering::Relaxed);
                }
            },
            VoiceSignal::Resumed {
                me,
                after_restart,
                away,
            } => {
                let held_here = self.keep_after(st, held_here, away);
                if let Some(s) = st.sessions.get_mut(&session) {
                    let now = Instant::now();
                    s.resumed_at = Some(now);
                    s.cut_is_told(now);
                    if s.set_me(me) {
                        self.counters
                            .security_dropped
                            .fetch_add(1, Ordering::Relaxed);
                    }
                }
                if let Some(owner) = held_here {
                    if after_restart {
                        // The server lost the call with its restart: one
                        // ordinary voice_join brings it back.
                        self.rejoin(st, session, Some(owner), owner.channel, JoinWhy::Lost);
                        return;
                    }
                    Self::refresh_soon(st, owner);
                    self.submit(st, VoiceDirective::Resumed { owner });
                    // A resumed socket gets no roster: frames queued while
                    // it was down were never written, so the row is
                    // restated (the current client's `wsHandlers.ts`).
                    st.told = Told::default();
                    st.videos.trust_row();
                    self.sync_self(st, owner);
                }
            }
            VoiceSignal::State(row) => {
                if let Some(owner) = held_here
                    && st.sessions.get(&session).and_then(|s| s.me) == Some(row.user_id)
                    && let Some(join) = st.take_cut(session, row.channel_id)
                {
                    self.finish_switch(st, owner, join);
                    return;
                }
                if let Some(owner) = held_here.filter(|_| st.lost.is_some())
                    && self.lost_to_other_device(st, session, owner, &row)
                {
                    return;
                }
                if let Some(owner) = held_here
                    && row.channel_id == owner.channel
                {
                    self.note_own_row(st, session, owner, &row);
                    // Also a mute whose echo went with the connection, and
                    // which the user undid since.
                    self.sync_self(st, owner);
                    self.submit(
                        st,
                        VoiceDirective::Signal {
                            owner,
                            event: VoiceInboundEvent::State(participant(&row)),
                        },
                    );
                }
                self.on_roster_entry(st, session, &row, held_here);
            }
            VoiceSignal::Left { channel, user } => {
                self.on_left(st, session, channel, user, held_here)
            }
            VoiceSignal::Config {
                channel,
                bitrate,
                quality,
            } => {
                if let Some(owner) = held_here.filter(|o| o.channel == channel) {
                    Self::media_of(st, owner).sound = Some((bitrate, quality));
                    self.submit(st, VoiceDirective::SetMicBitrate { owner, bitrate });
                }
            }
            VoiceSignal::Watching(watching) => {
                self.set_others_watching(st, session, held_here, watching);
            }
            VoiceSignal::VideoCap(bps) => {
                if let Some(s) = st.sessions.get_mut(&session) {
                    s.video_cap = bps;
                }
                if let Some(owner) = held_here {
                    self.submit(st, VoiceDirective::SetVideoCap { owner, bps });
                }
            }
            VoiceSignal::VideoRefused {
                video,
                request,
                code,
            } => {
                if let Some(owner) = held_here {
                    self.video_refused(st, owner, video, request, code);
                }
            }
            VoiceSignal::SessionOver => {
                // Signed out, banned or replaced: the server has let the
                // call go itself.
                if let Some(owner) = held_here {
                    let reason = DisconnectReason::SessionEnded;
                    self.end_by_server(st, session, owner, reason, CallOwnership::None);
                }
            }
            VoiceSignal::Moved { to, by, afk } => {
                let waiting = st
                    .sessions
                    .get_mut(&session)
                    .and_then(|s| s.outstanding.as_mut());
                if let Some(owner) = held_here
                    && waiting.is_some()
                {
                    // Out of the held call the user joined a channel that
                    // hands out rooms: the switch goes on to theirs, unless
                    // it is the one they are in.
                    if owner.channel == to {
                        if let Some(s) = st.sessions.get_mut(&session) {
                            s.outstanding = None;
                        }
                    } else {
                        self.rejoin(st, session, None, to, JoinWhy::Moved);
                    }
                    return;
                }
                // A move is a server-side leave, then a rejoin by the client.
                let left = st
                    .sessions
                    .get_mut(&session)
                    .and_then(|s| s.server_left.take());
                let outstanding = st
                    .sessions
                    .get(&session)
                    .is_some_and(|s| s.outstanding.is_some());
                let moved = held_here.is_some() || left.is_some();
                if (moved || outstanding) && self.rejoin(st, session, held_here, to, JoinWhy::Moved)
                {
                    if moved {
                        self.notify_user(VoiceNotice::Moved {
                            session,
                            to,
                            by,
                            afk,
                        });
                    }
                    if let Some(o) = st
                        .sessions
                        .get_mut(&session)
                        .and_then(|s| s.outstanding.as_mut())
                    {
                        // Without a call before it, this is the user's own
                        // click on a join-to-create channel.
                        o.moved = moved;
                    }
                }
            }
            VoiceSignal::Disconnected { channel, end } => {
                // The `voice_leave` broadcast may have ended the call just
                // before; a join sent since cleared that.
                let left = st
                    .sessions
                    .get_mut(&session)
                    .and_then(|s| s.server_left.take())
                    .map(|(channel, _)| channel);
                let Some(of) = held_here.map(|o| o.channel).or(left) else {
                    return;
                };
                if channel.is_some_and(|c| c != of) {
                    // Late: about a call left before this one.
                    return;
                }
                if let Some(s) = st.sessions.get_mut(&session) {
                    // Not a call lost with the connection after all.
                    s.outstanding.take_if(|o| o.why == JoinWhy::Lost);
                    if held_here.is_none() && s.outstanding.is_some() {
                        // The user is on the way to another channel.
                        return;
                    }
                }
                self.notify_user(VoiceNotice::Disconnected {
                    session,
                    channel: of,
                    end,
                });
                // Ignored for the call unless this session holds it.
                let Some(owner) = held_here else { return };
                let (reason, ownership) = if end == CallEnd::OtherDevice {
                    (
                        DisconnectReason::MovedToOtherDevice,
                        CallOwnership::ElsewhereOnAccount {
                            channel: channel.unwrap_or(owner.channel),
                        },
                    )
                } else {
                    (DisconnectReason::RemovedByServer, CallOwnership::None)
                };
                self.end_by_server(st, session, owner, reason, ownership);
            }
            VoiceSignal::Forbidden => {
                let now = Instant::now();
                let Some(s) = st.sessions.get_mut(&session) else {
                    return;
                };
                // Without a call it is about something else.
                s.forbidden_at = held_here.map(|_| now);
                let left = (s.server_left)
                    .take_if(|(_, at)| now.saturating_duration_since(*at) < SAME_EVICTION);
                if let Some((channel, _)) = left {
                    self.notify_user(VoiceNotice::Disconnected {
                        session,
                        channel,
                        end: CallEnd::Refused(WsErrorCode::Forbidden),
                    });
                }
            }
            VoiceSignal::JoinFailed {
                request,
                code,
                sent,
            } => {
                let attempt = st.attempt;
                let Some(s) = st.sessions.get_mut(&session) else {
                    return;
                };
                // Also for a join another replaced: no token is due for it.
                s.stay_refused(request);
                let Some(out) = s.outstanding.take_if(|o| o.request == request) else {
                    return;
                };
                let back = held_here.is_some_and(|o| o.channel == out.channel);
                let joined = code == Some(WsErrorCode::AlreadyJoined);
                if joined && !back && out.attempt == attempt {
                    let spare = s.spare.take_if(|(_, t)| t.channel == out.channel);
                    if let Some((answered, token)) = spare {
                        if let Some(answered) = answered {
                            s.stay_granted(answered, Instant::now());
                        }
                        self.grant(st, session, out, token, devices);
                        return;
                    }
                }
                // Dropped with the connection, or joined with no token here:
                // the server may have the user in that channel, where nobody
                // would hear them.
                let cut = sent && code.is_none();
                if out.leave_on_refusal || (cut && held_here.is_none()) || (joined && !back) {
                    Self::queue_leave(s, None, None);
                } else if cut {
                    s.cut = Some(CutSwitch {
                        join: out,
                        until: Instant::now() + CUT_WITHIN,
                    });
                }
                if back && joined {
                    // Back to the call the user never left.
                    return;
                }
                self.notify_user(Self::refusal(session, out, code));
            }
            _ => {}
        }
    }

    /// Call signals were dropped and this resync stands in for them: a
    /// held call the roster no longer lists ended on the server, and an
    /// outstanding join may have lost its answer, so it is given up with a
    /// `voice_leave`. Returns the call still held here.
    fn after_lost_signals(
        &self,
        st: &mut State,
        session: SessionId,
        roster: &[VoiceStateRow],
        held_here: Option<VoiceOwner>,
    ) -> Option<VoiceOwner> {
        let me = st.sessions.get(&session).and_then(|s| s.me);
        if let Some(owner) = held_here {
            let listed = roster
                .iter()
                .any(|r| Some(r.user_id) == me && r.channel_id == owner.channel);
            if listed {
                return held_here;
            }
            let switching = st
                .sessions
                .get(&session)
                .is_some_and(|s| s.outstanding.is_some());
            if !switching {
                self.notify_user(VoiceNotice::Disconnected {
                    session,
                    channel: owner.channel,
                    end: CallEnd::Unsaid,
                });
            }
            self.end_by_server(
                st,
                session,
                owner,
                DisconnectReason::RemovedByServer,
                CallOwnership::None,
            );
            return None;
        }
        if let Some(s) = st.sessions.get_mut(&session)
            && let Some(out) = s.outstanding.take()
        {
            Self::queue_leave(s, None, None);
            self.notify_user(Self::refusal(session, out, None));
        }
        None
    }

    fn on_left(
        &self,
        st: &mut State,
        session: SessionId,
        channel: ChannelId,
        user: UserId,
        held_here: Option<VoiceOwner>,
    ) {
        let now = Instant::now();
        let mut me = None;
        let mut resumed = false;
        let mut switching = false;
        if let Some(s) = st.sessions.get_mut(&session) {
            me = s.me;
            resumed = s
                .resumed_at
                .is_some_and(|at| now.saturating_duration_since(at) < REPLAY_WINDOW);
            switching = s.outstanding.is_some();
            let held = held_here.map(|o| o.request_id);
            if me == Some(user) && s.leave_ends_earlier_stay(channel, held, now) {
                return;
            }
            if me == Some(user) {
                s.spare.take_if(|(_, t)| t.channel == channel);
            }
        }
        if let Some(owner) = held_here
            && channel == owner.channel
        {
            if me == Some(user) {
                let room_lost = st.media_owner == Some(owner)
                    && st.media.was_connected
                    && !matches!(st.media.state, Some(EngineState::Connected { .. }));
                if !switching && (resumed || room_lost) {
                    // The server let the call go while this client could
                    // not hold it. A join now could take the call back from
                    // another device the user moved it to: what the server
                    // still has to say comes first.
                    st.lost.get_or_insert(now + LOST_SETTLE);
                    return;
                }
                // The server ended the held call, or left it for the channel
                // the user switches to.
                let reason = if switching {
                    DisconnectReason::UserLeft
                } else {
                    DisconnectReason::RemovedByServer
                };
                self.end_by_server(st, session, owner, reason, CallOwnership::None);
                let Some(s) = st.sessions.get_mut(&session) else {
                    return;
                };
                s.server_left = Some((channel, now));
                // Its reason may have overtaken the broadcast.
                let forbidden = (s.forbidden_at.take())
                    .is_some_and(|at| now.saturating_duration_since(at) < SAME_EVICTION);
                if forbidden && !switching {
                    s.server_left = None;
                    self.notify_user(VoiceNotice::Disconnected {
                        session,
                        channel,
                        end: CallEnd::Refused(WsErrorCode::Forbidden),
                    });
                }
                return;
            }
            self.submit(
                st,
                VoiceDirective::Signal {
                    owner,
                    event: VoiceInboundEvent::Left { channel, user },
                },
            );
            // Checked again when they come back. The engine says so too, after
            // whatever it still had to say about them.
            Self::media_of(st, owner).peer_left(user);
        }
        if let Some(s) = st.sessions.get_mut(&session)
            && s.me == Some(user)
            && s.ownership == (CallOwnership::ElsewhereOnAccount { channel })
        {
            s.ownership = CallOwnership::None;
            st.changed = true;
        }
    }

    /// The user's own `row` came after the server let the held call go: the
    /// account is in a call on another device, so this one is over.
    fn lost_to_other_device(
        &self,
        st: &mut State,
        session: SessionId,
        owner: VoiceOwner,
        row: &VoiceStateRow,
    ) -> bool {
        let Some(s) = st.sessions.get(&session) else {
            return false;
        };
        let own_join = s.outstanding.is_some_and(|o| o.channel == row.channel_id);
        if s.me != Some(row.user_id) || own_join {
            return false;
        }
        self.notify_user(VoiceNotice::Disconnected {
            session,
            channel: owner.channel,
            end: CallEnd::OtherDevice,
        });
        let ownership = CallOwnership::ElsewhereOnAccount {
            channel: row.channel_id,
        };
        let reason = DisconnectReason::MovedToOtherDevice;
        self.end_by_server(st, session, owner, reason, ownership);
        true
    }

    fn on_token(
        &self,
        st: &mut State,
        session: SessionId,
        t: TokenSignal,
        devices: DeviceSelection,
    ) {
        let now = Instant::now();
        let attempt = st.attempt;
        let held = st.held;
        let holds = held.is_some_and(|o| o.session_id == session);
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        let answered = t.request.or_else(|| s.answers(t.channel, now));
        let matches = s.outstanding.is_some_and(|o| {
            o.attempt == attempt && answered.map_or(o.channel == t.channel, |r| r == o.request)
        });
        let Some(out) = s.outstanding.filter(|_| matches) else {
            if let Some(owner) = held.filter(|o| holds && o.channel == t.channel)
                && let Some(refresh) = st.refresh.as_mut().filter(|r| r.awaited)
            {
                *refresh = Refresh {
                    due: now + REFRESH_EVERY,
                    awaited: false,
                };
                let token = VoiceToken(t.token);
                self.submit(st, VoiceDirective::RefreshToken { owner, token });
                return;
            }
            self.counters.stray_tokens.fetch_add(1, Ordering::Relaxed);
            if let Some(newer) = s.outstanding.as_mut() {
                // The server joined for a join that one replaced. A leave
                // now could end what it is granted.
                newer.leave_on_refusal = true;
                s.spare = Some((answered, t));
                return;
            }
            let held = held.filter(|_| holds);
            if held.is_some_and(|o| o.channel == t.channel) {
                return;
            }
            // The server joined for a join given up here: leave it.
            Self::queue_leave(s, None, None);
            if let Some(owner) = held {
                // And it left the held call for that one.
                self.notify_user(VoiceNotice::Disconnected {
                    session,
                    channel: owner.channel,
                    end: CallEnd::Unsaid,
                });
                let reason = DisconnectReason::RemovedByServer;
                self.end_by_server(st, session, owner, reason, CallOwnership::None);
            }
            return;
        };
        s.outstanding = None;
        self.grant(st, session, out, t, devices);
    }

    /// The server has joined the user to the channel of `out`, with `t`.
    fn grant(
        &self,
        st: &mut State,
        session: SessionId,
        out: Outstanding,
        t: TokenSignal,
        devices: DeviceSelection,
    ) {
        let now = Instant::now();
        for s in st.sessions.values_mut() {
            s.cut = None;
        }
        let held = st.held;
        let holds = held.is_some_and(|o| o.session_id == session);
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        s.server_left = None;
        s.spare = None;
        // Only a resume from here on replays what happened to this call.
        s.resumed_at = None;
        s.stay_granted(out.request, now);
        let Some(security) = s.security.clone() else {
            // Unreachable: `join` requires security and `set_me` gives up
            // the outstanding join when it drops it. Never leave the server
            // holding a join nobody will use.
            Self::queue_leave(s, None, None);
            return;
        };
        let owner = VoiceOwner {
            session_id: session,
            channel: out.channel,
            join_attempt: out.attempt,
            request_id: out.request,
        };
        if let Some(old) = held {
            // The call this one replaces. The server left it itself, unless
            // it is another server's.
            if holds {
                let reason = DisconnectReason::UserLeft;
                self.end_by_server(st, session, old, reason, CallOwnership::None);
            } else {
                let _ = self.end_held(st, old, DisconnectReason::UserLeft, None);
            }
        }
        if let Some(s) = st.sessions.get_mut(&session) {
            s.ownership = CallOwnership::HeldHere(owner);
        }
        st.held = Some(owner);
        st.held_moved = out.moved;
        st.refresh = Some(Refresh {
            due: now + REFRESH_EVERY,
            awaited: false,
        });
        st.own_row = None;
        // The server starts every join with nobody watched or heard, and
        // keeps the list over a resume: then it is not known.
        st.told = Told {
            watching: Some(Default::default()),
            ..Told::default()
        };
        st.videos.another_call();
        st.watching.clear();
        self.submit(
            st,
            VoiceDirective::Connect {
                owner,
                url: t.url.into(),
                token: VoiceToken(t.token),
                initial_role: if t.key_holder {
                    KeyRole::Holder
                } else {
                    KeyRole::Member
                },
                devices,
                security,
            },
        );
        self.send_controls(st, owner);
        self.sync_self(st, owner);
        // A resync of core's roster records the user's row (`own_row`)
        // whichever of the token and the `voice_state` came first.
        let asked = st
            .sessions
            .get(&session)
            .is_some_and(|s| s.handle.command(SessionCommand::VoiceResync).is_ok());
        if asked {
            self.counters.resyncs_asked.fetch_add(1, Ordering::Relaxed);
        }
        st.changed = true;
    }

    fn on_roster(
        &self,
        st: &mut State,
        session: SessionId,
        me: Option<UserId>,
        roster: &[VoiceStateRow],
        held_here: Option<VoiceOwner>,
        resync: Option<(&[Arc<VoiceE2eeAnnounceIn>], bool)>,
    ) {
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        if let Some(me) = me
            && s.set_me(me)
        {
            self.counters
                .security_dropped
                .fetch_add(1, Ordering::Relaxed);
        }
        let Some(me) = s.me else { return };
        if let Some(owner) = held_here {
            if let Some(row) = roster
                .iter()
                .find(|r| r.user_id == me && r.channel_id == owner.channel)
            {
                // As a `voice_state`.
                self.note_own_row(st, session, owner, row);
                // The row as the server has it now: anything the user
                // changed while it could not be told is restated. A
                // `ready` follows a new socket, which may have lost frames
                // queued for the old one; a resync comes on the same
                // socket, behind the frames already queued, so those stay
                // what the server has.
                if resync.is_none() {
                    st.told = Told::default();
                    st.videos.trust_row();
                } else {
                    // The videos are what the server can refuse, and the
                    // refusal may be among the signals that were dropped.
                    st.videos.trust_row();
                }
                self.sync_self(st, owner);
            }
            let participants: Vec<VoiceParticipant> = roster
                .iter()
                .filter(|r| r.channel_id == owner.channel)
                .map(participant)
                .collect();
            let event = match resync {
                Some((announces, lost)) => {
                    // This resync carries every signal the engine refused
                    // for the call: core built it after applying them.
                    let owed = st
                        .resync
                        .take_if(|o| o.owner == owner)
                        .is_some_and(|o| o.lost);
                    VoiceInboundEvent::Resync {
                        channel: owner.channel,
                        announces: announces
                            .iter()
                            .filter(|a| participants.iter().any(|p| p.user == a.user_id))
                            .map(|a| peer_announce(a))
                            .collect(),
                        participants,
                        lost: lost || owed,
                    }
                }
                None => VoiceInboundEvent::Roster {
                    channel: owner.channel,
                    participants,
                },
            };
            self.submit(st, VoiceDirective::Signal { owner, event });
            return;
        }
        let mine = roster
            .iter()
            .find(|r| r.user_id == me)
            .map(|r| r.channel_id);
        let pending = s.outstanding.map(|o| o.channel);
        s.ownership = match mine {
            Some(c) if pending != Some(c) => CallOwnership::ElsewhereOnAccount { channel: c },
            Some(_) => s.ownership,
            None => CallOwnership::None,
        };
        st.changed = true;
    }

    fn on_roster_entry(
        &self,
        st: &mut State,
        session: SessionId,
        row: &VoiceStateRow,
        held_here: Option<VoiceOwner>,
    ) {
        let Some(s) = st.sessions.get_mut(&session) else {
            return;
        };
        if held_here.is_some() || s.me != Some(row.user_id) {
            return;
        }
        if s.outstanding.is_some_and(|o| o.channel == row.channel_id) {
            return;
        }
        // The user is in voice without a local call: another device holds
        // it. Never a leave from here.
        s.ownership = CallOwnership::ElsewhereOnAccount {
            channel: row.channel_id,
        };
        st.changed = true;
    }
}
