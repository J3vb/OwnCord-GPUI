//! What a session tells the app and voice: connection state, voice signals and
//! frames, counters and the exit.

use crate::error::TerminalReason;
use crate::session::SelfState;
use owncord_proto::payloads::{
    CallEnd, VoiceDeafen, VoiceE2eeAnnounceIn, VoiceE2eeAnnounceOut, VoiceE2eeOfferIn,
    VoiceE2eeOfferOut, VoiceMute, VoiceQuality, VoiceSpeak, VoiceStateRow, VoiceTokenRefresh,
    VoiceWatch, VoiceWatching,
};
use owncord_proto::{ChannelId, RequestId, UserId, WsErrorCode};
use owncord_transport::{PendingCert, Unreached};
use secrecy::SecretString;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// One connection attempt within a session (section 3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AttemptId(pub u64);

/// The connection state the UI shows.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConnectionState {
    /// Dialling.
    Connecting {
        /// The attempt.
        attempt: AttemptId,
    },
    /// Connected and authenticated.
    Connected {
        /// The attempt.
        attempt: AttemptId,
        /// When an announced server restart (`server_restart`) drops the
        /// connection; everything works until then.
        restart_at: Option<std::time::Instant>,
    },
    /// Waiting before the next dial.
    Reconnecting {
        /// Failures counted so far.
        failures: u32,
        /// When the next dial starts (the "Retrying in 4 s" countdown).
        retry_at: std::time::Instant,
        /// Why the last dial failed; `None` while none did since the
        /// connection was lost.
        why: Option<Unreached>,
        /// Whether [`NetworkUp`](super::SessionCommand::NetworkUp) (Retry now) dials at once:
        /// `false` while waiting out an announced server restart.
        can_retry_now: bool,
    },
    /// `SERVER_BUSY`: waiting silently.
    ServerBusy,
    /// The server answered, but this build could not read what it sent at
    /// sign-in (`auth_ok` or `ready`), so there is nothing to show. Waiting
    /// before the next dial, which asks for the full state again.
    Unreadable {
        /// When the next dial starts.
        retry_at: std::time::Instant,
    },
    /// Paused until the user confirms the certificate (TLS-5).
    Paused(PendingCert),
    /// Ended for good.
    Terminal(TerminalReason),
    /// Torn down.
    Closed,
}

/// Voice signalling from core to the client's voice orchestrator (section
/// 9.2), ordered and lossless: when the queue is full the session sends a
/// [`VoiceSignal::Resync`] with the whole roster once there is room again.
#[non_exhaustive]
pub enum VoiceSignal {
    /// A full `ready` was applied.
    Ready {
        /// The signed-in user.
        me: UserId,
        /// Everyone in voice.
        roster: Vec<VoiceStateRow>,
        /// The previous socket dropped after a `server_restart`
        /// announcement: the server no longer lists a call held here, and a
        /// [`VoiceSignal::Resumed`] with `after_restart` follows.
        after_restart: bool,
        /// Every entry of the roster was read. When not, a call held here
        /// that it does not list may still be the server's.
        complete: bool,
        /// How long the server was not heard before this, by the wall clock:
        /// time asleep counts.
        away: Duration,
    },
    /// The socket is authenticated again (after `ready` when there was a
    /// full resync, otherwise after `auth_ok`).
    Resumed {
        /// The signed-in user.
        me: UserId,
        /// The previous socket dropped after a `server_restart`
        /// announcement: a call held here rejoins with one ordinary
        /// `voice_join`.
        after_restart: bool,
        /// As in [`VoiceSignal::Ready`].
        away: Duration,
    },
    /// `voice_token`.
    Token {
        /// The channel.
        channel: ChannelId,
        /// The envelope id, when the reply carried it.
        request: Option<RequestId>,
        /// Signalling URL as sent.
        url: String,
        /// Loopback-only direct URL.
        direct_url: Option<String>,
        /// The access token.
        token: SecretString,
        /// Initial E2EE role.
        key_holder: bool,
    },
    /// `voice_state`, or whatever else put somebody in a voice channel.
    State(VoiceStateRow),
    /// `voice_leave` broadcast, or whatever else took somebody out of a
    /// voice channel: the signals always add up to the roster on the screen.
    Left {
        /// The channel.
        channel: ChannelId,
        /// The user.
        user: UserId,
    },
    /// `voice_moved`.
    Moved {
        /// The new channel.
        to: ChannelId,
        /// The moderator who moved the user, when there was one.
        by: Option<UserId>,
        /// Moved to the AFK channel for being idle.
        afk: bool,
    },
    /// `voice_disconnected`.
    Disconnected {
        /// The channel of the ended call.
        channel: Option<ChannelId>,
        /// Why.
        end: CallEnd,
    },
    /// An `error` FORBIDDEN about no request of this client, while no join
    /// waits for its answer: the server sends it with the `voice_leave` of a
    /// user who may no longer be in the channel of their call.
    Forbidden,
    /// The outstanding `voice_join` failed: refused (`code`) or not sent or
    /// unanswered because the socket was down (`code: None`).
    JoinFailed {
        /// The join's request id.
        request: RequestId,
        /// The refusal code.
        code: Option<WsErrorCode>,
        /// It went out, so that the server may have taken it.
        sent: bool,
        /// How long the server wants no other one.
        retry_after: Option<Duration>,
    },
    /// `voice_e2ee_announce` of a peer in this user's voice channel (live
    /// or from `voice_roster`). Core keeps the latest per peer for
    /// [`VoiceSignal::Resync`]. An announce without its own identity key
    /// carries the member's published one.
    Announce(Arc<VoiceE2eeAnnounceIn>),
    /// `voice_e2ee_offer` relayed to this user.
    Offer(VoiceE2eeOfferIn),
    /// `voice_config`: the audio settings of a voice channel just joined.
    Config {
        /// The channel.
        channel: ChannelId,
        /// Bit rate to send the microphone with, bit/s.
        bitrate: u32,
        /// The server's name for that sound.
        quality: VoiceQuality,
    },
    /// `voice_speaking`: the ring a member of this user's voice channel
    /// reports for itself (`None`: no verdict). Dropped when the queue is
    /// full: a lit ring is repeated every second.
    Speaking {
        /// The member.
        user: UserId,
        /// Lit, dark or no verdict.
        speaking: Option<bool>,
    },
    /// The server refused the last [`VoiceFrame::Video`] of this video.
    VideoRefused {
        /// Which one.
        video: OwnVideo,
        /// Its request id.
        request: RequestId,
        /// The refusal code, when this build knows it.
        code: Option<WsErrorCode>,
    },
    /// The server refused the last [`VoiceFrame::Mute`] or
    /// [`VoiceFrame::Deafen`].
    SelfStateRefused {
        /// Which one.
        state: SelfState,
        /// The refusal code, when this build knows it.
        code: Option<WsErrorCode>,
        /// How long the server wants no other one.
        retry_after: Option<Duration>,
    },
    /// The most this server lets a person send in video, in bit/s (`0`: no
    /// limit). Sent once it is known and when it changes.
    VideoCap(u64),
    /// What the others in this user's voice channel watch and hear, all of
    /// it each time; those who do neither are not in it.
    Watching(Arc<[VoiceWatching]>),
    /// The session ended for good ([`ConnectionState::Terminal`]): a call held
    /// here is over.
    SessionOver,
    /// The queue overflowed: rebuild the call state from this roster.
    Resync {
        /// Everyone in voice.
        roster: Vec<VoiceStateRow>,
        /// The latest announce of each peer still in this user's channel,
        /// identity keys filled in as for [`VoiceSignal::Announce`].
        announces: Vec<Arc<VoiceE2eeAnnounceIn>>,
        /// As [`VoiceSignal::Watching`].
        watching: Arc<[VoiceWatching]>,
        /// Signals a roster cannot rebuild (more than the parked limit)
        /// were dropped too: the held call and an outstanding join are
        /// reconciled against the roster.
        lost: bool,
    },
}

impl VoiceSignal {
    /// The signals of a connection that is back; a roster is only counted.
    fn fmt_back(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ready {
                me,
                roster,
                after_restart,
                complete,
                away,
            } => f
                .debug_struct("Ready")
                .field("me", me)
                .field("roster", &roster.len())
                .field("after_restart", after_restart)
                .field("complete", complete)
                .field("away", away)
                .finish(),
            Self::Resumed {
                me,
                after_restart,
                away,
            } => f
                .debug_struct("Resumed")
                .field("me", me)
                .field("after_restart", after_restart)
                .field("away", away)
                .finish(),
            _ => Ok(()),
        }
    }
}

impl std::fmt::Debug for VoiceSignal {
    /// Never prints the token or URLs (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ready { .. } | Self::Resumed { .. } => self.fmt_back(f),
            Self::Token {
                channel,
                request,
                key_holder,
                ..
            } => f
                .debug_struct("Token")
                .field("channel", channel)
                .field("request", request)
                .field("key_holder", key_holder)
                .finish_non_exhaustive(),
            Self::State(row) => f.debug_tuple("State").field(row).finish(),
            Self::Left { channel, user } => f
                .debug_struct("Left")
                .field("channel", channel)
                .field("user", user)
                .finish(),
            Self::Moved { to, by, afk } => f
                .debug_struct("Moved")
                .field("to", to)
                .field("by", by)
                .field("afk", afk)
                .finish(),
            Self::Disconnected { channel, end } => f
                .debug_struct("Disconnected")
                .field("channel", channel)
                .field("end", end)
                .finish(),
            Self::Forbidden => f.write_str("Forbidden"),
            Self::JoinFailed {
                request,
                code,
                sent,
                retry_after,
            } => f
                .debug_struct("JoinFailed")
                .field("request", request)
                .field("code", code)
                .field("sent", sent)
                .field("retry_after", retry_after)
                .finish(),
            Self::Announce(a) => f
                .debug_struct("Announce")
                .field("user", &a.user_id)
                .finish_non_exhaustive(),
            Self::Offer(o) => f
                .debug_struct("Offer")
                .field("from", &o.from_user_id)
                .finish_non_exhaustive(),
            Self::Config {
                channel,
                bitrate,
                quality,
            } => f
                .debug_struct("Config")
                .field("channel", channel)
                .field("bitrate", bitrate)
                .field("quality", quality)
                .finish(),
            Self::Watching(watching) => f.debug_tuple("Watching").field(&watching.len()).finish(),
            Self::Speaking { user, speaking } => f
                .debug_struct("Speaking")
                .field("user", user)
                .field("speaking", speaking)
                .finish(),
            Self::VideoRefused {
                video,
                request,
                code,
            } => f
                .debug_struct("VideoRefused")
                .field("video", video)
                .field("request", request)
                .field("code", code)
                .finish(),
            Self::SelfStateRefused {
                state,
                code,
                retry_after,
            } => f
                .debug_struct("SelfStateRefused")
                .field("state", state)
                .field("code", code)
                .field("retry_after", retry_after)
                .finish(),
            Self::VideoCap(bps) => f.debug_tuple("VideoCap").field(bps).finish(),
            Self::SessionOver => f.write_str("SessionOver"),
            Self::Resync {
                roster,
                announces,
                watching,
                lost,
            } => f
                .debug_struct("Resync")
                .field("roster", &roster.len())
                .field("announces", &announces.len())
                .field("watching", &watching.len())
                .field("lost", lost)
                .finish(),
        }
    }
}

impl VoiceSignal {
    /// A [`VoiceSignal::Resync`] roster carries everything this signal
    /// says, so it may be dropped when the queue is full.
    pub(super) fn rebuilt_by_resync(&self) -> bool {
        matches!(
            self,
            Self::State(_)
                | Self::Left { .. }
                | Self::Announce(_)
                | Self::Watching(_)
                | Self::Resync { .. }
        )
    }

    /// Worth nothing late: dropped, with no resync, when the queue has no
    /// room.
    pub(super) fn is_passing(&self) -> bool {
        matches!(self, Self::Speaking { .. })
    }
}

/// Whether a `voice_leave` reached the socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaveOutcome {
    /// Written to the open socket (the writer wrote the frame).
    Sent,
    /// The socket is down: `leave_owed` is set and the leave is sent once
    /// after the next `auth_ok`, before `ready` is applied (section 4.5
    /// step 5). During teardown the caller records it on the profile.
    Owed,
}

/// One of this user's videos in a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnVideo {
    /// Their camera.
    Camera,
    /// Their shared screen.
    Screen,
}

/// A client frame of the call held here.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum VoiceFrame {
    /// `voice_e2ee_announce`.
    Announce(VoiceE2eeAnnounceOut),
    /// `voice_e2ee_offer`.
    Offer(VoiceE2eeOfferOut),
    /// `voice_speak`.
    Speak(VoiceSpeak),
    /// `voice_watch`.
    Watch(VoiceWatch),
    /// `voice_mute`: the user's own mute, so the others see it.
    Mute(VoiceMute),
    /// `voice_deafen`: the user's own deafen.
    Deafen(VoiceDeafen),
    /// `voice_camera` or `voice_screenshare`: one of the user's videos is on
    /// or off. A refusal comes back as [`VoiceSignal::VideoRefused`] with
    /// `request`.
    Video {
        /// Which one.
        video: OwnVideo,
        /// The envelope id of the frame.
        request: RequestId,
        /// On or off.
        enabled: bool,
    },
    /// `voice_token_refresh`: a fresh access token for the call.
    RefreshToken(VoiceTokenRefresh),
}

/// Counters for diagnostics and tests.
#[derive(Debug, Default)]
pub struct SessionCounters {
    /// Sequenced frames dropped as duplicates.
    pub duplicates: AtomicU64,
    /// Frames of a type this build does not know.
    pub unknown_types: AtomicU64,
    /// Known frames, and entries of `ready` and `channel_activity`, that
    /// failed typed decode.
    pub decode_failures: AtomicU64,
    /// Attempts ended because the reducer queue was full.
    pub reader_overflows: AtomicU64,
    /// `cseq` gaps seen.
    pub cseq_gaps: AtomicU64,
    /// Voice signals replaced by a resync.
    pub voice_dropped: AtomicU64,
    /// Voice frames from the server outside its limits, dropped.
    pub voice_frames_refused: AtomicU64,
    /// Call frames not written: no open socket or a full writer queue.
    pub voice_frames_unsent: AtomicU64,
    /// Sequenced frames applied.
    pub applied: AtomicU64,
    /// Connection attempts started.
    pub attempts: AtomicU64,
    /// `auth` frames sent with `wake: true`.
    pub wake_dials: AtomicU64,
}

pub(super) fn bump(c: &AtomicU64) {
    c.fetch_add(1, Ordering::Relaxed);
}

/// What the session left behind when it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SessionExit {
    /// The terminal reason, if it ended for good.
    pub terminal: Option<TerminalReason>,
    /// A `voice_leave` is still owed (record it on the profile).
    pub leave_owed: bool,
    /// The task was aborted at the deadline instead of closing gracefully.
    pub aborted: bool,
}
