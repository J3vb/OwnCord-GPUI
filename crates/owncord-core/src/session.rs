//! `ServerSession`: one sign-in to one (server, account) (sections 3.4, 4.5).
//!
//! One session task owns the domain state, the outbox, the subscriptions
//! and the connection state machine; it is the reducer. Per connection
//! attempt it starts a reader task and a writer task (split socket), and
//! joins both before the next dial, so attempts never overlap. The task
//! list, queues and ordering guarantees are in
//! `docs/architecture-notes/session.md`.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use owncord_proto::payloads::{
    ActivityEntry, Auth, AuthError, AuthOk, ChannelActivity, ChannelCreate, ChannelDelete,
    ChannelFocus, ChannelUpdate, ChatBulkDeleted, ChatDeleted, ChatEdited, ChatMessage, ChatPinned,
    ChatSendOk, ClientPayload, DmChannelClose, DmChannelOpen, ErrorFrame, MarkRead, MemberBan,
    MemberJoin, MemberTimeouts, MemberUpdate, MemberUpdateBatch, MentionCount, MessageLinkPreviews,
    MessagePage, Ping, Presence, PresenceBatch, ReactionUpdate, ReadState, Ready, ReplaySource,
    RolesUpdate, ServerPayload, ServerRestart, ThreadChanged, ThreadCreateOk, ThreadDeleted,
    ThreadFocus, ThreadFollowOk, ThreadFollowUpdate, ThreadUpdateOk, Typing, TypingStart,
    UserUpdate, VoiceCamera, VoiceConfig, VoiceDeafen, VoiceDisconnected, VoiceE2eeAnnounceIn,
    VoiceE2eeAnnounceOut, VoiceE2eeOfferIn, VoiceE2eeOfferOut, VoiceJoin, VoiceLeaveRequest,
    VoiceLeft, VoiceMoved, VoiceMute, VoiceQuality, VoiceRosterFrame, VoiceSpeak, VoiceSpeaking,
    VoiceStateFrame, VoiceStateRow, VoiceTokenFrame, VoiceTokenRefresh, VoiceWatch,
};
use owncord_proto::{
    ChannelId, ClientFrame, ClientMessageId, DmRequestId, Envelope, MessageId, PROTOCOL_EPOCH,
    RequestId, ServerMsgType, SessionId, UserId, WsErrorCode,
};
use owncord_text::is_blank;
use owncord_transport::{PendingCert, TransportError, WsEvent};
use secrecy::zeroize::Zeroizing;
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{Instant, Interval, MissedTickBehavior, sleep_until};
use tokio_util::sync::CancellationToken;

use crate::accumulator::DeltaSink;
use crate::actions::{ActionOutcome, MessageAction, PendingActions};
use crate::alerts::{AlertMemory, AlertSink, LiveAlert, ReplayGate};
use crate::asset_api::AssetSource;
use crate::connection::{
    Backoff, Connector, CseqTracker, FrameReader, FrameWriter, READER_QUEUE, READER_QUEUE_BYTES,
    SeqState, SeqVerdict, SessionConfig, Socket, WRITER_QUEUE, WallClock, gap_delay, jitter,
};
use crate::delta::{DeltaGroup, DeltaKind, Rev, WindowKey};
use crate::dm_api::DmSource;
use crate::error::{Busy, TerminalReason};
use crate::history::{HistoryQuery, HistorySource, PAGE_LIMIT};
use crate::members::ReadyMembers;
use crate::outbox::{Delivery, MAX_RETRY_WINDOW, OutboxError, ReplyTo};
use crate::read_state::ReadPanes;
use crate::rows::{FailReason, MessageKey, MessageRow, clean_name};
use crate::state::{DomainState, FetchTicket, JumpStart, Me, PageDir, PageTicket};
use crate::subscriptions::{SubAction, Subscriptions, VisiblePanes};

mod msg_actions;
mod thread_actions;

/// Capacity of the session command queue (UI -> client commands, 256).
pub const COMMAND_QUEUE: usize = 256;
/// Capacity of the core -> voice orchestration queue (256, section 3.3).
pub const VOICE_QUEUE: usize = 256;
/// Capacity of the history result queue.
const HISTORY_QUEUE: usize = 64;
/// At most this many `after` pages fill a gap during one revalidation.
const MAX_GAP_PAGES: usize = 5;
/// Waits before each new try of a revalidation that failed in transport or
/// with a 5xx (then the window stays stale until the next `auth_ok`); any
/// other failure is not tried again.
const FETCH_RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
/// Voice signals that a roster cannot rebuild, kept while the voice queue
/// is full (section 3.3).
const VOICE_PARKED: usize = 16;
/// [`SessionCommand::Ping`]s waiting at most.
const MAX_PINGS: usize = 4;
/// A PC clock within this of the server's mints ids the server takes.
const CLOCK_SLACK_MS: u64 = 60_000;
/// After the graceful deadline of [`ServerSession::finish`], how long the
/// task has to abort and join the tasks it owns.
const KILL_GRACE: Duration = Duration::from_millis(250);
/// The longest wait before a refused `thread_focus` goes out again.
const MAX_THREAD_FOCUS_WAIT: Duration = Duration::from_secs(10);
/// A channel or thread just focused is read once more this much later: a
/// message posted between its read and the server applying the focus comes
/// by neither.
const LATE_READ_AFTER: Duration = Duration::from_secs(2);
/// Room for the `auth` frame around its token and identity key, so it is
/// serialised into one buffer without reallocating.
const AUTH_FRAME_ROOM: usize = 4096;
/// Codes a `voice_join` refusal may carry when the server sent no `id`
/// (protocol.md "voice_join").
const JOIN_REFUSAL_CODES: &[WsErrorCode] = &[
    WsErrorCode::ChannelFull,
    WsErrorCode::VoiceError,
    WsErrorCode::Forbidden,
    WsErrorCode::NotFound,
    WsErrorCode::BadRequest,
    WsErrorCode::RateLimited,
    WsErrorCode::AlreadyJoined,
    WsErrorCode::Internal,
    WsErrorCode::TimedOut,
    WsErrorCode::PasswordRequired,
    WsErrorCode::WrongPassword,
];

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
        /// Whether [`SessionCommand::NetworkUp`] (Retry now) dials at once:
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
    /// `voice_state`.
    State(VoiceStateRow),
    /// `voice_leave` broadcast.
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
        /// "Call moved to another device".
        moved_to_other_device: bool,
    },
    /// The outstanding `voice_join` failed: refused (`code`) or not sent or
    /// unanswered because the socket was down (`code: None`).
    JoinFailed {
        /// The join's request id.
        request: RequestId,
        /// The refusal code.
        code: Option<WsErrorCode>,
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
    /// The server refused the last [`VoiceFrame::Camera`].
    CameraRefused {
        /// Its request id.
        request: RequestId,
        /// The refusal code, when this build knows it.
        code: Option<WsErrorCode>,
    },
    /// The most this server lets a person send in video, in bit/s (`0`: no
    /// limit). Sent once it is known and when it changes.
    VideoCap(u64),
    /// The queue overflowed: rebuild the call state from this roster.
    Resync {
        /// Everyone in voice.
        roster: Vec<VoiceStateRow>,
        /// The latest announce of each peer still in this user's channel,
        /// identity keys filled in as for [`VoiceSignal::Announce`].
        announces: Vec<Arc<VoiceE2eeAnnounceIn>>,
        /// Signals a roster cannot rebuild (more than the parked limit)
        /// were dropped too: the held call and an outstanding join are
        /// reconciled against the roster.
        lost: bool,
    },
}

impl std::fmt::Debug for VoiceSignal {
    /// Never prints the token or URLs (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ready {
                me,
                roster,
                after_restart,
                complete,
            } => f
                .debug_struct("Ready")
                .field("me", me)
                .field("roster", &roster.len())
                .field("after_restart", after_restart)
                .field("complete", complete)
                .finish(),
            Self::Resumed { me, after_restart } => f
                .debug_struct("Resumed")
                .field("me", me)
                .field("after_restart", after_restart)
                .finish(),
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
            Self::Disconnected {
                channel,
                moved_to_other_device,
            } => f
                .debug_struct("Disconnected")
                .field("channel", channel)
                .field("moved_to_other_device", moved_to_other_device)
                .finish(),
            Self::JoinFailed { request, code } => f
                .debug_struct("JoinFailed")
                .field("request", request)
                .field("code", code)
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
            Self::Speaking { user, speaking } => f
                .debug_struct("Speaking")
                .field("user", user)
                .field("speaking", speaking)
                .finish(),
            Self::CameraRefused { request, code } => f
                .debug_struct("CameraRefused")
                .field("request", request)
                .field("code", code)
                .finish(),
            Self::VideoCap(bps) => f.debug_tuple("VideoCap").field(bps).finish(),
            Self::Resync {
                roster,
                announces,
                lost,
            } => f
                .debug_struct("Resync")
                .field("roster", &roster.len())
                .field("announces", &announces.len())
                .field("lost", lost)
                .finish(),
        }
    }
}

impl VoiceSignal {
    /// A [`VoiceSignal::Resync`] roster carries everything this signal
    /// says, so it may be dropped when the queue is full.
    fn rebuilt_by_resync(&self) -> bool {
        matches!(
            self,
            Self::State(_) | Self::Left { .. } | Self::Announce(_) | Self::Resync { .. }
        )
    }

    /// Worth nothing late: dropped, with no resync, when the queue has no
    /// room.
    fn is_passing(&self) -> bool {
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

/// A session command (UI -> client -> session).
#[non_exhaustive]
pub enum SessionCommand {
    /// Send a chat message through the outbox.
    Send {
        /// Correlation id for the first write.
        request: RequestId,
        /// Target channel.
        channel: ChannelId,
        /// Text.
        content: String,
        /// The message it replies to.
        replying: Option<ReplyTo>,
        /// Its files, still uploading: the message is held until
        /// [`SessionCommand::FilesReady`].
        files: Option<HeldFiles>,
        /// The minted `client_message_id`, or why the outbox refused it.
        reply: oneshot::Sender<Result<ClientMessageId, OutboxError>>,
    },
    /// The uploads of a held message are done: send it.
    FilesReady {
        /// The message.
        id: ClientMessageId,
        /// The uploads, in order.
        files: Arc<[owncord_proto::payloads::Attachment]>,
        /// When the server may forget them (this device's clock, Unix ms).
        until_ms: u64,
    },
    /// The uploads of a held message failed or were cancelled, or (`None`)
    /// run again.
    FilesHeld {
        /// The message.
        id: ClientMessageId,
        /// Why its row shows as failed.
        failed: Option<FailReason>,
    },
    /// User Retry of a failed message (same id).
    Retry {
        /// The message.
        id: ClientMessageId,
        /// The result.
        reply: oneshot::Sender<Result<(), OutboxError>>,
    },
    /// Discard a failed message.
    Discard {
        /// The message.
        id: ClientMessageId,
    },
    /// The viewer types in a channel: a `typing_start` goes out at most once
    /// per [`crate::typing::TYPING_SEND_INTERVAL`] and channel. Dropped
    /// while offline and where the viewer may not send.
    Typing {
        /// The channel, DM or thread.
        channel: ChannelId,
    },
    /// Reads the message requests again (Retry after a failed read).
    ReadRequests,
    /// Asks the server for a sign of life now (the connection test).
    /// Answered when its next `pong` arrives; dropped unanswered while
    /// offline, when the connection drops, or past [`MAX_PINGS`] waiting.
    Ping {
        /// Answered by the `pong`.
        reply: oneshot::Sender<()>,
    },
    /// Mark channels, DMs or threads as read without opening them: their
    /// badges clear at once, the marks go out as the rate allows (kept
    /// while offline).
    MarkRead {
        /// Which ones.
        channels: Vec<ChannelId>,
    },
    /// `voice_join` (the orchestrator decides `user_initiated`).
    VoiceJoin {
        /// The envelope id.
        request: RequestId,
        /// The voice channel.
        channel: ChannelId,
        /// Only for a user click.
        user_initiated: bool,
        /// The channel's password, when the user typed one.
        password: Option<SecretString>,
    },
    /// `voice_leave`, sent only for a call held here.
    VoiceLeave {
        /// Whether it reached the socket.
        reply: oneshot::Sender<LeaveOutcome>,
    },
    /// The orchestrator needs the call state again (the engine refused a
    /// call signal): a [`VoiceSignal::Resync`] follows, after any signals
    /// already waiting.
    VoiceResync,
    /// Read one page of older history into a window (section 4.8). Ignored
    /// while a page or revalidation of the window runs, or when nothing is
    /// older.
    LoadOlder {
        /// The window.
        window: WindowKey,
    },
    /// Read one page of newer history into a window detached from the live
    /// tail. Ignored otherwise.
    LoadNewer {
        /// The window.
        window: WindowKey,
    },
    /// The reader is at the live edge: trim loaded history back to the live
    /// size.
    ReleaseHistory {
        /// The window.
        window: WindowKey,
    },
    /// The reader saw `channel` up to `message` while scrolling through
    /// unread messages short of the end: it is read that far.
    Seen {
        /// The conversation.
        channel: ChannelId,
        /// The newest message seen.
        message: MessageId,
    },
    /// Show the newest messages: a detached window is revalidated, which
    /// replaces it with the newest page. A jump to a message not yet
    /// answered is dropped.
    JumpToPresent {
        /// The window.
        window: WindowKey,
    },
    /// Show `window` around `message` (section 4.8): answered with
    /// `DeltaKind::JumpTarget` after the rows. A window not open yet takes
    /// the jump when it opens; offline, the reconnect's revalidation reads
    /// around the message.
    JumpToMessage {
        /// The window.
        window: WindowKey,
        /// The message.
        message: owncord_proto::MessageId,
    },
    /// A frame of the call held here. The orchestrator queues one only for
    /// the call it holds, under its state lock, so it is ahead of that
    /// call's `voice_leave`. Written only to an open socket; otherwise
    /// dropped and counted, never queued (the engine announces again after
    /// a resume, section 9.4).
    VoiceFrame(VoiceFrame),
    /// The viewer's own status and, when set, custom status line (`""`
    /// clears it). Waits for the server's budget ([`crate::presence`]).
    SetPresence(crate::presence::PresenceChange),
    /// The user is away (no input for the auto-idle delay) or back: an
    /// Online becomes an automatic Idle, and only that Idle becomes Online
    /// again ([`crate::presence::PresenceOut::away`]).
    Away(bool),
    /// The OS reports the network came back, or the user pressed Retry
    /// now: probe at once (section 4.5). A backoff wait ends at once; an
    /// announced restart or `SERVER_BUSY` wait does not.
    NetworkUp,
    /// The user confirmed the pending certificate: dial again.
    ResumeAfterCert,
    /// The user marked the server as read: every channel, no DM.
    MarkServerRead,
    /// Opens (or creates) the 1:1 DM with a user over REST, then reads the
    /// fresh DM list (a reopen sends the caller no frame). Answered with
    /// the DM once the list holds it.
    OpenDm {
        /// The other user.
        user: UserId,
        /// The DM, or why it could not be opened.
        reply: oneshot::Sender<Result<ChannelId, crate::error::ApiError>>,
    },
    /// Closes a 1:1 DM or leaves a group over REST; the server confirms
    /// with `dm_channel_close`.
    CloseDm {
        /// The DM.
        channel: ChannelId,
        /// Whether the server took it.
        reply: oneshot::Sender<Result<(), crate::error::ApiError>>,
    },
    /// Decides a waiting DM message request over REST. The request leaves
    /// the list when the server says yes; an accept also reads the DM list
    /// and answers the DM it opened. A 409 or 404 reads the inbox again.
    DmRequest {
        /// The request.
        id: DmRequestId,
        /// What to do with it.
        decision: crate::dm_api::RequestDecision,
        /// The DM an accept opened (`None` for the other decisions), or
        /// why the server refused.
        reply: dm_requests::DecisionReply,
    },
    /// A group DM route (see [`GroupDmOp`]). A reply that carries the
    /// summary is applied to the DM list at once, unless a close or a newer
    /// `dm_channel_open` for the group already arrived; one without (a
    /// `204`) leaves the list to the frame. Answered with the group.
    GroupDm {
        /// The route and its arguments.
        op: GroupDmOp,
        /// The group, or why the route failed.
        reply: oneshot::Sender<Result<ChannelId, crate::error::ApiError>>,
    },
    /// Saves the signed-in user's profile over REST. The session adds the
    /// user's own username (read from their member row) and answers when
    /// the server has. The new values reach the member row through the
    /// server's `user_update`.
    UpdateProfile {
        /// What to change.
        changes: crate::profile_api::ProfileChanges,
        /// Whether the server took it; [`crate::error::ApiError::Unavailable`]
        /// when the user's member row is not known yet.
        reply: oneshot::Sender<Result<(), crate::error::ApiError>>,
    },
    /// One call of the privacy routes ([`crate::privacy_api`]); the reply
    /// answers when the server has.
    Privacy {
        /// What to ask.
        call: crate::privacy_api::PrivacyCall,
        /// The server's answer; [`crate::error::ApiError::Unavailable`]
        /// while the session ends.
        reply: oneshot::Sender<Result<crate::privacy_api::PrivacyReply, crate::error::ApiError>>,
    },
    /// Edit, delete, react to or pin `message` in `channel` (see
    /// [`crate::actions`]).
    Act {
        /// The envelope id of the frame (unused for a pin, which is REST).
        request: RequestId,
        /// The message's channel or DM.
        channel: ChannelId,
        /// The message.
        message: owncord_proto::MessageId,
        /// What to do.
        action: MessageAction,
        /// How it ended.
        reply: oneshot::Sender<ActionOutcome>,
    },
    /// A DM call or voice moderation command (see
    /// [`crate::actions::CallAction`]).
    CallAct {
        /// The envelope id of the frame.
        request: RequestId,
        /// What to do.
        action: crate::actions::CallAction,
        /// How it ended.
        reply: oneshot::Sender<ActionOutcome>,
    },
    /// Whether the user is in the voice channel `channel` with nobody else.
    AloneIn {
        /// The voice channel.
        channel: ChannelId,
        /// The answer.
        reply: oneshot::Sender<bool>,
    },
    /// Creates, changes, deletes or follows a thread.
    ThreadAct {
        /// The envelope id of the frame.
        request: RequestId,
        /// What to do.
        action: crate::threads::ThreadAction,
        /// How it ended.
        reply: oneshot::Sender<ActionOutcome>,
    },
    /// Pins or unpins a channel or DM in the viewer's sidebar. The new
    /// list arrives as [`DeltaKind::SidebarPinsChanged`].
    SetSidebarPin {
        /// The envelope id of the frame.
        request: RequestId,
        /// The channel or DM.
        channel: ChannelId,
        /// Pin or unpin.
        pinned: bool,
        /// How it ended.
        reply: oneshot::Sender<ActionOutcome>,
    },
    /// Read a page of `channel`'s threads (REST); they join the known set.
    LoadThreads {
        /// The parent channel.
        channel: ChannelId,
        /// Open or archived, and the cursor.
        query: crate::history::ThreadQuery,
        /// The page.
        reply: thread_actions::ThreadsReply,
    },
    /// Read `thread` alone (REST); it joins the known set before the reply.
    LoadThread {
        /// The thread.
        thread: ChannelId,
        /// Whether it is known now, gone, or could not be read.
        reply: oneshot::Sender<crate::delta::JumpLanding>,
    },
    /// Read the pins of `channel` (REST), most recently pinned first.
    LoadPins {
        /// The channel or DM.
        channel: ChannelId,
        /// The pinned messages as rows.
        reply: oneshot::Sender<Result<Vec<Arc<MessageRow>>, crate::error::ApiError>>,
    },
    /// Read `message` of `channel` alone (REST).
    LoadMessage {
        /// The channel or DM.
        channel: ChannelId,
        /// The message.
        message: MessageId,
        /// The message as a row, `None` when it is not there.
        reply: oneshot::Sender<Result<Option<Arc<MessageRow>>, crate::error::ApiError>>,
    },
    /// Read who reacted to `message` with `emoji` (REST), oldest first.
    LoadReactionUsers {
        /// The channel or DM.
        channel: ChannelId,
        /// The message.
        message: MessageId,
        /// The emoji as the reaction carries it.
        emoji: String,
        /// The users.
        reply: oneshot::Sender<
            Result<Vec<owncord_proto::payloads::ReactionUser>, crate::error::ApiError>,
        >,
    },
    /// Graceful close (teardown step 3).
    Close {
        /// Answered when the socket is closed.
        reply: oneshot::Sender<()>,
    },
}

impl std::fmt::Debug for SessionCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::Send { .. } => "Send",
            Self::FilesReady { .. } => "FilesReady",
            Self::FilesHeld { .. } => "FilesHeld",
            Self::Retry { .. } => "Retry",
            Self::Discard { .. } => "Discard",
            Self::MarkRead { .. } => "MarkRead",
            Self::Typing { .. } => "Typing",
            Self::ReadRequests => "ReadRequests",
            Self::Ping { .. } => "Ping",
            Self::VoiceJoin { .. } => "VoiceJoin",
            Self::VoiceLeave { .. } => "VoiceLeave",
            Self::VoiceResync => "VoiceResync",
            Self::LoadOlder { .. } => "LoadOlder",
            Self::LoadNewer { .. } => "LoadNewer",
            Self::ReleaseHistory { .. } => "ReleaseHistory",
            Self::JumpToPresent { .. } => "JumpToPresent",
            Self::Seen { .. } => "Seen",
            Self::JumpToMessage { .. } => "JumpToMessage",
            Self::VoiceFrame(_) => "VoiceFrame",
            Self::SetPresence(_) => "SetPresence",
            Self::Away(_) => "Away",
            Self::NetworkUp => "NetworkUp",
            Self::ResumeAfterCert => "ResumeAfterCert",
            Self::MarkServerRead => "MarkServerRead",
            Self::OpenDm { .. } => "OpenDm",
            Self::CloseDm { .. } => "CloseDm",
            Self::GroupDm { .. } => "GroupDm",
            Self::DmRequest { .. } => "DmRequest",
            Self::UpdateProfile { .. } => "UpdateProfile",
            Self::Privacy { .. } => "Privacy",
            Self::Act { .. } => "Act",
            Self::LoadPins { .. } => "LoadPins",
            Self::LoadMessage { .. } => "LoadMessage",
            Self::LoadReactionUsers { .. } => "LoadReactionUsers",
            Self::CallAct { .. } => "CallAct",
            Self::AloneIn { .. } => "AloneIn",
            Self::ThreadAct { .. } => "ThreadAct",
            Self::SetSidebarPin { .. } => "SetSidebarPin",
            Self::LoadThreads { .. } => "LoadThreads",
            Self::LoadThread { .. } => "LoadThread",
            Self::Close { .. } => "Close",
        };
        f.write_str(name)
    }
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
    /// `voice_camera`: the user's camera is on or off. A refusal comes back
    /// as [`VoiceSignal::CameraRefused`] with `request`.
    Camera {
        /// The envelope id of the frame.
        request: RequestId,
        /// On or off.
        camera: VoiceCamera,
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

fn bump(c: &AtomicU64) {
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

/// Everything a session needs.
pub struct SessionParams {
    /// The sign-in.
    pub session_id: SessionId,
    /// Session token (KEY-5).
    pub token: SecretString,
    /// This device's voice identity key (section 4.5 step 2).
    pub identity_public_key: Option<String>,
    /// Timings.
    pub config: SessionConfig,
    /// Dials the socket.
    pub connector: Arc<dyn Connector>,
    /// Reads history for revalidation.
    pub history: Arc<dyn HistorySource>,
    /// The DM routes.
    pub dms: Arc<dyn DmSource>,
    /// The custom emoji and sticker lists, read at each `ready`.
    pub assets: Arc<dyn AssetSource>,
    /// The profile route.
    pub profile_source: Arc<dyn crate::profile_api::ProfileSource>,
    /// The privacy routes.
    pub privacy_source: Arc<dyn crate::privacy_api::PrivacySource>,
    /// The warm start: shown first, saved while the session runs (D-194).
    /// `None` keeps nothing on disk.
    pub warm: Option<crate::warm::Warm>,
    /// Messages the last run left unsent, and where the outbox is kept.
    /// `None` keeps nothing on disk.
    pub unsent: Option<crate::outbox::Unsent>,
    /// Wall clock (wake detection, `client_message_id` time).
    pub clock: Arc<dyn WallClock>,
    /// Receives delta groups; never blocks.
    pub sink: Arc<dyn DeltaSink>,
    /// Receives alert inputs for notifications; never blocks.
    pub alerts: Option<Arc<dyn AlertSink>>,
    /// Voice signals to the orchestrator (capacity [`VOICE_QUEUE`]).
    pub voice: mpsc::Sender<VoiceSignal>,
    /// The visible panes.
    pub panes: watch::Receiver<VisiblePanes>,
    /// A first sign-in: the 20 s / 70 s first-auth deadline applies.
    pub first_sign_in: bool,
    /// A `voice_leave` owed from an earlier session of this profile.
    pub leave_owed: bool,
    /// Seed for jitter (tests); `None` seeds from the OS.
    pub rng_seed: Option<u64>,
    /// Parent token (the client's root token).
    pub parent: CancellationToken,
}

impl std::fmt::Debug for SessionParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionParams")
            .field("session_id", &self.session_id)
            .finish_non_exhaustive()
    }
}

/// A cheap handle for commands. Every method is a bounded `try_send` that
/// answers at once (section 3.2).
#[derive(Debug, Clone)]
pub struct SessionHandle {
    id: SessionId,
    commands: mpsc::Sender<SessionCommand>,
    state: watch::Receiver<ConnectionState>,
    counters: Arc<SessionCounters>,
}

/// Room reserved in a session's command queue: each [`CommandRoom::send`]
/// uses one reserved place. Places not used are given back on drop.
pub struct CommandRoom<'a>(mpsc::PermitIterator<'a, SessionCommand>);

impl std::fmt::Debug for CommandRoom<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandRoom")
            .field("left", &self.0.len())
            .finish()
    }
}

impl CommandRoom<'_> {
    /// Queues `cmd` in a reserved place.
    ///
    /// # Errors
    ///
    /// [`Busy`] when every reserved place is used.
    pub fn send(&mut self, cmd: SessionCommand) -> Result<(), Busy> {
        let permit = self.0.next().ok_or(Busy)?;
        permit.send(cmd);
        Ok(())
    }
}

/// Places in the queue of [`HeldFiles::settled`]. After a
/// [`Delivery::Lapsed`] the next one needs a new release, or is the end, so
/// two never wait behind another.
const DELIVERY_QUEUE: usize = 2;

/// The files of a message sent while they upload.
#[derive(Debug)]
pub struct HeldFiles {
    /// What its row shows meanwhile.
    pub shown: Arc<[owncord_proto::payloads::Attachment]>,
    /// Told what becomes of the message (`DELIVERY_QUEUE` places); dropped
    /// with the session.
    pub settled: mpsc::Sender<Delivery>,
}

/// A queued send: its correlation id and the outbox's answer.
#[derive(Debug)]
pub struct SendTicket {
    /// The request id.
    pub request: RequestId,
    /// The minted `client_message_id`, or why the outbox refused it.
    pub result: oneshot::Receiver<Result<ClientMessageId, OutboxError>>,
}

fn random_bytes() -> [u8; 16] {
    *uuid::Uuid::new_v4().as_bytes()
}

/// A fresh envelope id.
pub fn new_request_id() -> RequestId {
    RequestId::from_random_bytes(random_bytes())
}

impl SessionHandle {
    /// The session.
    pub fn id(&self) -> SessionId {
        self.id
    }

    /// The connection state.
    pub fn state(&self) -> watch::Receiver<ConnectionState> {
        self.state.clone()
    }

    /// The counters.
    pub fn counters(&self) -> &SessionCounters {
        &self.counters
    }

    /// Queues any command.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the queue is full or the session is gone.
    pub fn command(&self, cmd: SessionCommand) -> Result<(), Busy> {
        self.commands.try_send(cmd).map_err(|_| Busy)
    }

    /// Reserves `n` places in the command queue, so the next `n` sends
    /// through the returned room are never refused.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the queue has fewer than `n` free places or the
    /// session is gone; nothing is reserved then.
    pub fn reserve(&self, n: usize) -> Result<CommandRoom<'_>, Busy> {
        self.commands
            .try_reserve_many(n)
            .map(CommandRoom)
            .map_err(|_| Busy)
    }

    /// Sends a chat message.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn send_message(&self, channel: ChannelId, content: String) -> Result<SendTicket, Busy> {
        self.send_reply(channel, content, None)
    }

    /// Sends a chat message that may reply to another.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn send_reply(
        &self,
        channel: ChannelId,
        content: String,
        replying: Option<ReplyTo>,
    ) -> Result<SendTicket, Busy> {
        self.send(channel, content, replying, None)
    }

    /// Sends a chat message with files that are still uploading: its row
    /// shows at once, its frame goes out after
    /// [`SessionCommand::FilesReady`]. The receiver answers when the message
    /// is stored or discarded, and before that each time it needs new
    /// uploads ([`Delivery::Lapsed`]).
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn send_with_files(
        &self,
        channel: ChannelId,
        content: String,
        replying: Option<ReplyTo>,
        shown: Arc<[owncord_proto::payloads::Attachment]>,
    ) -> Result<(SendTicket, mpsc::Receiver<Delivery>), Busy> {
        let (settled, delivery) = mpsc::channel(DELIVERY_QUEUE);
        let files = Some(HeldFiles { shown, settled });
        Ok((self.send(channel, content, replying, files)?, delivery))
    }

    fn send(
        &self,
        channel: ChannelId,
        content: String,
        replying: Option<ReplyTo>,
        files: Option<HeldFiles>,
    ) -> Result<SendTicket, Busy> {
        let request = new_request_id();
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::Send {
            request,
            channel,
            content,
            replying,
            files,
            reply,
        })?;
        Ok(SendTicket { request, result })
    }

    /// Opens (or creates) the 1:1 DM with `user`; the receiver answers with
    /// the DM once the session's DM list holds it.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn open_dm(
        &self,
        user: UserId,
    ) -> Result<oneshot::Receiver<Result<ChannelId, crate::error::ApiError>>, Busy> {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::OpenDm { user, reply })?;
        Ok(result)
    }

    /// Closes a 1:1 DM or leaves a group; the DM leaves the list when the
    /// server's `dm_channel_close` arrives.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn close_dm(
        &self,
        channel: ChannelId,
    ) -> Result<oneshot::Receiver<Result<(), crate::error::ApiError>>, Busy> {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::CloseDm { channel, reply })?;
        Ok(result)
    }

    /// Decides a waiting message request; the receiver answers with the DM
    /// an accept opened (`None` for ignore, delete and block) once the
    /// server has taken it.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn decide_request(
        &self,
        id: DmRequestId,
        decision: crate::dm_api::RequestDecision,
    ) -> Result<oneshot::Receiver<Result<Option<ChannelId>, crate::error::ApiError>>, Busy> {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::DmRequest {
            id,
            decision,
            reply,
        })?;
        Ok(result)
    }

    /// Saves the signed-in user's profile; the receiver answers when the
    /// server has. The new values arrive as `user_update`.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn update_profile(
        &self,
        changes: crate::profile_api::ProfileChanges,
    ) -> Result<oneshot::Receiver<Result<(), crate::error::ApiError>>, Busy> {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::UpdateProfile { changes, reply })?;
        Ok(result)
    }

    /// Makes one call of the privacy routes; the receiver answers when the
    /// server has.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn privacy(
        &self,
        call: crate::privacy_api::PrivacyCall,
    ) -> Result<
        oneshot::Receiver<Result<crate::privacy_api::PrivacyReply, crate::error::ApiError>>,
        Busy,
    > {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::Privacy { call, reply })?;
        Ok(result)
    }

    /// Runs a group DM route; the receiver answers with the group (the new
    /// one for a create) once the route succeeded.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn group_dm(
        &self,
        op: GroupDmOp,
    ) -> Result<oneshot::Receiver<Result<ChannelId, crate::error::ApiError>>, Busy> {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::GroupDm { op, reply })?;
        Ok(result)
    }
}

/// One group DM route with its arguments (api.md "Group DMs").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupDmOp {
    /// `POST /dms/group`.
    Create {
        /// 2 to 9 other users.
        recipients: Vec<UserId>,
        /// The name, or `""`.
        name: String,
    },
    /// `PATCH /dms/{id}`.
    Rename {
        /// The group.
        channel: ChannelId,
        /// The new name; `""` clears it.
        name: String,
    },
    /// `POST /dms/{id}/members`.
    AddMembers {
        /// The group.
        channel: ChannelId,
        /// 1 to 9 users.
        users: Vec<UserId>,
    },
    /// `DELETE /dms/{id}/members/{user}` (owner only).
    RemoveMember {
        /// The group.
        channel: ChannelId,
        /// The member to remove.
        user: UserId,
    },
    /// `PUT /dms/{id}/owner` (owner only).
    TransferOwner {
        /// The group.
        channel: ChannelId,
        /// The new owner, a member.
        user: UserId,
    },
    /// `DELETE /dms/{id}/icon`.
    RemoveIcon {
        /// The group.
        channel: ChannelId,
    },
}

/// A running session. Dropping it aborts the task; [`ServerSession::finish`]
/// closes it gracefully and joins it.
#[derive(Debug)]
pub struct ServerSession {
    handle: SessionHandle,
    stop: CancellationToken,
    /// Fired at the graceful deadline: the task aborts and joins every
    /// task it owns, then ends.
    kill: CancellationToken,
    task: Option<tokio::task::JoinHandle<SessionExit>>,
}

impl Drop for ServerSession {
    fn drop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
}

impl ServerSession {
    /// Starts the session task. It dials at once.
    pub fn spawn(params: SessionParams) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel(COMMAND_QUEUE);
        let (state_tx, state_rx) = watch::channel(ConnectionState::Connecting {
            attempt: AttemptId(0),
        });
        let stop = params.parent.child_token();
        let counters = Arc::new(SessionCounters::default());
        let handle = SessionHandle {
            id: params.session_id,
            commands: cmd_tx,
            state: state_rx,
            counters: Arc::clone(&counters),
        };
        let kill = CancellationToken::new();
        let task = Task::new(
            params,
            cmd_rx,
            state_tx,
            stop.clone(),
            kill.clone(),
            counters,
        );
        Self {
            handle,
            stop,
            kill,
            task: Some(tokio::spawn(task.run())),
        }
    }

    /// A command handle.
    pub fn handle(&self) -> SessionHandle {
        self.handle.clone()
    }

    /// The session id.
    pub fn id(&self) -> SessionId {
        self.handle.id
    }

    /// Teardown step 1 (synchronous): stops processing and reconnecting.
    /// The socket stays open for a final `voice_leave` and the graceful
    /// close of [`ServerSession::finish`].
    pub fn begin_teardown(&self) {
        self.stop.cancel();
    }

    /// Teardown step 3: graceful close within `deadline`. At the deadline
    /// the task aborts and joins every task it owns (within a short grace)
    /// before this returns.
    pub async fn finish(mut self, deadline: Duration) -> SessionExit {
        let until = Instant::now() + deadline;
        self.stop.cancel();
        let (reply, _done) = oneshot::channel();
        // `Close` is delivered even when the command queue is full: the
        // task keeps draining commands until it arrives.
        if let Err(TrySendError::Full(close)) = self
            .handle
            .commands
            .try_send(SessionCommand::Close { reply })
        {
            let _ = tokio::time::timeout_at(until, self.handle.commands.send(close)).await;
        }
        let Some(mut task) = self.task.take() else {
            return SessionExit::default();
        };
        let aborted = SessionExit {
            aborted: true,
            ..SessionExit::default()
        };
        match tokio::time::timeout_at(until, &mut task).await {
            Ok(Ok(exit)) => exit,
            Ok(Err(_)) => aborted,
            Err(_) => {
                self.kill.cancel();
                match tokio::time::timeout(KILL_GRACE, &mut task).await {
                    Ok(Ok(exit)) => SessionExit {
                        aborted: true,
                        ..exit
                    },
                    Ok(Err(_)) => aborted,
                    Err(_) => {
                        // Last resort: dropping the task drops its JoinSets,
                        // which aborts their tasks.
                        task.abort();
                        let _ = task.await;
                        aborted
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The session task
// ---------------------------------------------------------------------------

enum Inbound {
    /// A frame, holding its share of [`READER_QUEUE_BYTES`] until handled.
    Text(String, OwnedSemaphorePermit),
    Activity,
    Closed,
    Failed,
}

enum Outbound {
    Text(String),
    /// The `auth` frame: zeroized when dropped unwritten.
    Secret(Zeroizing<String>),
    /// `voice_leave`: the writer answers `reply` once the frame is written
    /// and counts it out of `leaves_unwritten`.
    Leave {
        text: String,
        reply: Option<oneshot::Sender<LeaveOutcome>>,
    },
    Ping,
    Close,
}

enum Wait {
    Now,
    For(Duration),
    /// A `server_restart` redial: a network-return signal does not shorten it.
    Restart(Instant),
    /// `SERVER_BUSY`: wait at least this long.
    Busy(Duration),
    /// The sign-in frames could not be read; may be cut short like `For`.
    Unreadable(Duration),
}

enum AttemptEnd {
    /// The socket dropped or failed; `healthy` says how long it was
    /// authenticated.
    Dropped { healthy: Option<Duration> },
    /// `SERVER_BUSY` before `auth_ok`.
    Busy(Duration),
    /// A `cseq` gap or unreadable frame: redial now with `last_seq`.
    GapResume,
    /// `auth_ok` or `ready` did not decode: the connection is of no use.
    Unreadable,
    /// A terminal outcome.
    Terminal(TerminalReason),
    /// Teardown began: the writer is kept for the final frames.
    Stopped,
}

#[derive(PartialEq, Eq)]
enum Phase {
    AwaitingAuth,
    Connected(Instant),
}

/// The pages one revalidation read.
struct Fetched {
    /// The newest page first, then the `after` pages that fill the gap.
    pages: Vec<MessagePage>,
    /// The pages reach the window's resident rows.
    contiguous: bool,
}

/// What a revalidation read.
enum FetchReply {
    /// The newest page and the gap pages.
    Tail(Fetched),
    /// The history around the window's anchor (a jump).
    Around(owncord_proto::payloads::AroundPage),
}

/// What a history fetch task delivers.
type FetchResult = (FetchTicket, Result<FetchReply, crate::error::ApiError>);

/// What a history page task delivers.
/// What a DM task delivers to the session.
enum DmDone {
    Opened(DmOpened),
    /// The list read again after a delete, with the close count at its start.
    Reread(
        Result<owncord_proto::payloads::DmList, crate::error::ApiError>,
        u64,
    ),
    Group(Box<GroupDone>),
    RequestRead(Box<dm_requests::RequestsRead>),
    RequestDecided(Box<dm_requests::RequestDecided>),
    BlocksRead(Box<blocks::BlocksRead>),
    BlockWritten(Box<blocks::BlockWritten>),
}

/// A group DM route answered.
struct GroupDone {
    channel: ChannelId,
    /// The close and `dm_channel_open` counts when the route was called.
    marks: crate::state::DmMarks,
    /// The summary the route answered with; `None` for a `204`.
    summary: Option<owncord_proto::payloads::DmSummary>,
    reply: oneshot::Sender<Result<ChannelId, crate::error::ApiError>>,
}

/// A DM opened over REST and the list read after it.
struct DmOpened {
    channel: ChannelId,
    /// The DM close count when the list was asked for.
    closes: u64,
    list: Result<owncord_proto::payloads::DmList, crate::error::ApiError>,
    reply: oneshot::Sender<Result<ChannelId, crate::error::ApiError>>,
}

type PageResult = (PageTicket, Result<MessagePage, crate::error::ApiError>);

/// The live socket of the current attempt.
struct Live {
    id: AttemptId,
    out: mpsc::Sender<Outbound>,
    tasks: JoinSet<()>,
    cancel: CancellationToken,
}

struct AttemptCtx {
    phase: Phase,
    cseq: CseqTracker,
    base: Instant,
    last_rx: Arc<AtomicU64>,
    overflow: Arc<Notify>,
    overflowed: Arc<AtomicBool>,
    writer_failed: Arc<Notify>,
    auth_deadline: Instant,
    gap_at: Option<Instant>,
    wake_at: Option<Instant>,
    wake_deadline: Option<Instant>,
    last_tick: Instant,
    last_tick_wall: u64,
    expect_ready: bool,
    /// `auth_ok` named a replay source this build does not know: a `ready`
    /// that comes anyway starts a new seq epoch.
    source_unknown: bool,
    /// The `last_seq` of this attempt's `auth`.
    asked_from: u64,
    /// The server replayed what came after `asked_from`.
    replayed: bool,
    /// The newest voice frame applied on this attempt, per user.
    voice_seqs: HashMap<UserId, u64>,
}

/// The shortest and the longest a server's `Retry-After` holds the next
/// dial.
const MIN_BUSY_WAIT: Duration = Duration::from_secs(5);
const MAX_BUSY_WAIT: Duration = Duration::from_secs(60);

/// How long an announced drop may be late before the announcement no longer
/// counts: the restart was given up, or the frame was a replayed old one.
const RESTART_GRACE: Duration = Duration::from_secs(30);

struct RestartPlan {
    drop_at: Instant,
    offset: Duration,
    /// Whether the user is told.
    shown: bool,
}

struct Task {
    id: SessionId,
    token: SecretString,
    identity_key: Option<String>,
    cfg: SessionConfig,
    connector: Arc<dyn Connector>,
    history: Arc<dyn HistorySource>,
    clock: Arc<dyn WallClock>,
    sink: Arc<dyn DeltaSink>,
    alerts: Option<Arc<dyn AlertSink>>,
    replay: ReplayGate,
    alert_memory: AlertMemory,
    voice_tx: mpsc::Sender<VoiceSignal>,
    voice_resync_owed: bool,
    /// The app's last word on whether the user is away from the PC.
    user_away: bool,
    /// A signal a roster cannot rebuild was dropped: the owed resync says
    /// so.
    voice_lost: bool,
    /// Signals a roster cannot rebuild, waiting for room in order.
    voice_parked: VecDeque<VoiceSignal>,
    /// A signal was dropped behind the parked ones: a resync is owed after
    /// them (a resync before them would reach the orchestrator before the
    /// `Token` that makes the call, and its keys would be discarded).
    voice_resync_after: bool,
    /// The resync after the parked signals says signals were lost.
    voice_lost_after: bool,
    panes: watch::Receiver<VisiblePanes>,
    /// The panes sender is alive; once it is gone the last panes stay in
    /// effect and the `changed` arm is switched off.
    panes_open: bool,
    commands: mpsc::Receiver<SessionCommand>,
    state_tx: watch::Sender<ConnectionState>,
    stop: CancellationToken,
    kill: CancellationToken,
    /// The client's root token. Attempt tokens are its children, not the
    /// session stop token's: teardown keeps the writer for the final
    /// `voice_leave` and the close frame after `stop` fired.
    root: CancellationToken,
    counters: Arc<SessionCounters>,
    rng: fastrand::Rng,

    domain: DomainState,
    subs: Subscriptions,
    seq: SeqState,
    rev: Rev,
    backoff: Backoff,
    attempts: u64,
    full_state_owed: bool,
    /// The last attempt ended with a sign-in that could not be read.
    unreadable: bool,
    wake_next_dial: bool,
    leave_owed: bool,
    /// The request of the newest `thread_focus`, and when to send it again
    /// after the server had no budget for it.
    thread_focus_sent: Option<RequestId>,
    thread_focus_at: Option<Instant>,
    /// Focused windows still to be read once more, and when.
    late_reads: Vec<(WindowKey, Instant)>,
    /// `voice_leave` frames queued to a writer and not yet written.
    leaves_unwritten: Arc<AtomicUsize>,
    restart: Option<RestartPlan>,
    restart_recovery: bool,
    first_auth: Option<(Instant, Instant)>,
    gap_streak: u32,
    last_gap: Option<Instant>,
    outstanding_join: Option<(RequestId, ChannelId)>,
    /// The last `voice_join` written, until it is refused. Its refusal still
    /// counts after a token of the channel: that one may have answered an
    /// earlier join.
    last_join: Option<RequestId>,
    desk: call_frames::CallDesk,
    /// The last `voice_camera` written.
    camera_frame: Option<RequestId>,
    /// The video limit last signalled.
    video_cap: u64,
    presence: crate::presence::PresenceOut,
    typing_out: crate::typing::TypingOut,
    /// [`SessionCommand::Ping`]s waiting for a `pong`.
    pings: Vec<oneshot::Sender<()>>,
    terminal: Option<TerminalReason>,
    close_reply: Option<oneshot::Sender<()>>,
    history_tx: mpsc::Sender<FetchResult>,
    history_rx: mpsc::Receiver<FetchResult>,
    dms: Arc<dyn DmSource>,
    profile_source: Arc<dyn crate::profile_api::ProfileSource>,
    privacy_source: Arc<dyn crate::privacy_api::PrivacySource>,
    dm_tx: mpsc::Sender<DmDone>,
    dm_rx: mpsc::Receiver<DmDone>,
    assets: Arc<dyn AssetSource>,
    lists_tx: mpsc::Sender<server_frames::ListsRead>,
    lists_rx: mpsc::Receiver<server_frames::ListsRead>,
    /// The warm start: the seed until `run` shows it, then where it saves.
    warm_seed: Option<crate::warm::WarmStart>,
    warm_sink: Option<Arc<dyn crate::warm::WarmSink>>,
    /// The last warm start shown or handed to the sink.
    warm_saved: Option<crate::warm::WarmStart>,
    /// When the next save may run; `None` until the first `ready`.
    warm_next: Option<Instant>,
    /// `mark_read`s wait: this attempt has no `auth_ok` yet, or its `ready`
    /// is still to come (its counters are read less the marks still queued).
    marks_held: bool,
    /// The channel the main pane of this session showed last.
    last_main: Option<ChannelId>,
    /// A save failed: the next one runs even without a change.
    warm_failed: Arc<AtomicBool>,
    page_tx: mpsc::Sender<PageResult>,
    page_rx: mpsc::Receiver<PageResult>,
    /// Results of message-action REST calls and row rechecks.
    act_tx: mpsc::Sender<msg_actions::ActResult>,
    act_rx: mpsc::Receiver<msg_actions::ActResult>,
    /// Edits, deletes and reactions waiting for their answer.
    actions: PendingActions,
    /// The messages with files still in the outbox: who learns what became
    /// of them.
    file_sends: HashMap<ClientMessageId, mpsc::Sender<Delivery>>,
    /// The DM list is being read again.
    rereading_dms: bool,
    /// A `ready` has told the server's clock in this session.
    clock_known: bool,
    aux: JoinSet<()>,
    /// Limit on pin calls.
    action_calls: Arc<tokio::sync::Semaphore>,
    /// Limit on side reads.
    read_calls: Arc<tokio::sync::Semaphore>,
    /// Limit on reads of who reacted.
    hover_calls: Arc<tokio::sync::Semaphore>,
    /// Limit on recheck reads.
    recheck_calls: Arc<tokio::sync::Semaphore>,
    /// Rows with a recheck read waiting or running: a second request for
    /// one is dropped, as the running read reads again when a change
    /// arrives while it runs.
    rechecking: std::collections::HashSet<(WindowKey, owncord_proto::MessageId)>,
    /// Messages with a pin call running.
    pinning: std::collections::HashSet<owncord_proto::MessageId>,
    /// The running fetch of each window (its generation): a newer fetch of
    /// the window aborts it.
    fetches: HashMap<WindowKey, (u64, AbortHandle)>,
    /// The running history page of each window (its page generation): a
    /// revalidation of the window aborts it, as its result would be dropped.
    pages: HashMap<WindowKey, (u64, AbortHandle)>,
}

impl Task {
    fn new(
        p: SessionParams,
        commands: mpsc::Receiver<SessionCommand>,
        state_tx: watch::Sender<ConnectionState>,
        stop: CancellationToken,
        kill: CancellationToken,
        counters: Arc<SessionCounters>,
    ) -> Self {
        let (history_tx, history_rx) = mpsc::channel(HISTORY_QUEUE);
        let (page_tx, page_rx) = mpsc::channel(HISTORY_QUEUE);
        let (dm_tx, dm_rx) = mpsc::channel(HISTORY_QUEUE);
        let (lists_tx, lists_rx) = mpsc::channel(4);
        let (act_tx, act_rx) = mpsc::channel(HISTORY_QUEUE);
        let limits = msg_actions::call_limits();
        let now = Instant::now();
        let seed = p.warm.as_ref().and_then(|w| w.seed.as_ref());
        let idle_chosen = seed.is_some_and(|s| s.idle_chosen);
        let mut domain = DomainState::new();
        if let Some(unsent) = p.unsent {
            domain.outbox_mut().restore(unsent);
        }
        Self {
            id: p.session_id,
            token: p.token,
            identity_key: p
                .identity_public_key
                .filter(|k| Auth::identity_key_is_valid(k)),
            backoff: Backoff::new(p.config.backoff_base, p.config.backoff_cap),
            first_auth: p.first_sign_in.then(|| (now, now + p.config.first_auth)),
            cfg: p.config,
            connector: p.connector,
            history: p.history,
            dms: p.dms,
            profile_source: p.profile_source,
            privacy_source: p.privacy_source,
            dm_tx,
            dm_rx,
            assets: p.assets,
            lists_tx,
            lists_rx,
            warm_seed: p.warm.as_ref().and_then(|w| w.seed.clone()),
            warm_sink: p.warm.map(|w| w.sink),
            warm_saved: None,
            warm_next: None,
            marks_held: true,
            last_main: None,
            warm_failed: Arc::new(AtomicBool::new(false)),
            clock: p.clock,
            root: p.parent.clone(),
            sink: p.sink,
            alerts: p.alerts,
            replay: ReplayGate::default(),
            alert_memory: AlertMemory::default(),
            voice_tx: p.voice,
            voice_resync_owed: false,
            user_away: false,
            voice_lost: false,
            voice_resync_after: false,
            voice_lost_after: false,
            voice_parked: VecDeque::new(),
            panes: p.panes,
            panes_open: true,
            commands,
            state_tx,
            stop,
            kill,
            counters,
            rng: p
                .rng_seed
                .map_or_else(fastrand::Rng::new, fastrand::Rng::with_seed),
            domain,
            subs: Subscriptions::new(),
            seq: SeqState::default(),
            rev: Rev::default(),
            attempts: 0,
            full_state_owed: false,
            unreadable: false,
            wake_next_dial: false,
            leave_owed: p.leave_owed,
            thread_focus_sent: None,
            thread_focus_at: None,
            late_reads: Vec::new(),
            leaves_unwritten: Arc::new(AtomicUsize::new(0)),
            restart: None,
            restart_recovery: false,
            gap_streak: 0,
            last_gap: None,
            outstanding_join: None,
            last_join: None,
            desk: call_frames::CallDesk::default(),
            camera_frame: None,
            video_cap: 0,
            presence: crate::presence::PresenceOut::new(idle_chosen),
            typing_out: crate::typing::TypingOut::default(),
            pings: Vec::new(),
            terminal: None,
            close_reply: None,
            history_tx,
            history_rx,
            page_tx,
            page_rx,
            act_tx,
            act_rx,
            actions: PendingActions::default(),
            file_sends: HashMap::new(),
            rereading_dms: false,
            clock_known: false,
            aux: JoinSet::new(),
            action_calls: limits.0,
            read_calls: Arc::new(tokio::sync::Semaphore::new(msg_actions::MAX_READ_CALLS)),
            hover_calls: Arc::new(tokio::sync::Semaphore::new(msg_actions::MAX_HOVER_CALLS)),
            recheck_calls: limits.1,
            pinning: std::collections::HashSet::new(),
            rechecking: std::collections::HashSet::new(),
            fetches: HashMap::new(),
            pages: HashMap::new(),
        }
    }

    // ----- outputs ---------------------------------------------------------

    fn alert(&self, alert: LiveAlert) {
        if let Some(sink) = self.alerts.as_ref().filter(|_| !self.stop.is_cancelled()) {
            sink.offer(self.id, alert);
        }
    }

    fn emit(&mut self, kinds: Vec<DeltaKind>) {
        if kinds.is_empty() || self.stop.is_cancelled() {
            return;
        }
        self.rev = self.rev.next();
        let outcome = self.sink.push(DeltaGroup::new(self.id, self.rev, kinds));
        for w in outcome.overflowed {
            self.rev = self.rev.next();
            let snap = self.domain.snapshot(w, self.rev);
            let _ = self
                .sink
                .push(DeltaGroup::new(self.id, self.rev, vec![snap]));
        }
    }

    /// Before `row` is applied: another user it moves out of a channel has
    /// left that one, which the call held there has to hear.
    fn voice_left_behind(&mut self, row: &VoiceStateRow) {
        let user = row.user_id;
        if self.domain.me().is_some_and(|me| me.id == user) {
            return;
        }
        if let Some(channel) = self
            .domain
            .voice_channel_of(user)
            .filter(|channel| *channel != row.channel_id)
        {
            self.voice(VoiceSignal::Left { channel, user });
        }
    }

    /// A peer's announce: refused outside the server's limits, kept for a
    /// resync, and signalled only when kept (an announce from outside this
    /// user's channel reaches nobody).
    fn voice_announce(&mut self, a: VoiceE2eeAnnounceIn) {
        if !a.within_limits() {
            bump(&self.counters.voice_frames_refused);
            return;
        }
        let a = Arc::new(a);
        if self.domain.apply_voice_announce(Arc::clone(&a)) {
            let a = self.domain.voice_announce_with_identity(&a);
            self.voice(VoiceSignal::Announce(a));
        }
    }

    /// Signals again each stored announce whose identity key, filled from
    /// its member, differs from `before` (the member's published key
    /// changed), so the engine verifies it with the key published now.
    fn resignal_refilled(&mut self, before: &[(UserId, Option<String>)]) {
        for (user, fill) in self.domain.voice_identity_fills() {
            let changed = before.iter().any(|(u, old)| *u == user && *old != fill);
            if changed && let Some(a) = self.domain.voice_key_of(user) {
                self.voice(VoiceSignal::Announce(a));
            }
        }
    }

    /// Never waits. When the queue is full, a signal a roster can rebuild
    /// is dropped and a resync is owed, one worth nothing late
    /// ([`VoiceSignal::Speaking`]) is dropped; any other is parked and sent,
    /// in order, once there is room. Nothing overtakes a waiting signal.
    fn voice(&mut self, sig: VoiceSignal) {
        if self.stop.is_cancelled() {
            return;
        }
        self.flush_voice();
        if self.voice_backlog() {
            self.park_voice(sig);
            return;
        }
        if let Err(TrySendError::Full(sig)) = self.voice_tx.try_send(sig) {
            self.park_voice(sig);
        }
    }

    fn voice_backlog(&self) -> bool {
        self.voice_resync_owed || self.voice_resync_after || !self.voice_parked.is_empty()
    }

    fn park_voice(&mut self, sig: VoiceSignal) {
        if sig.is_passing() {
            bump(&self.counters.voice_dropped);
            return;
        }
        if sig.rebuilt_by_resync() || self.voice_parked.len() >= VOICE_PARKED {
            bump(&self.counters.voice_dropped);
            let lost = !sig.rebuilt_by_resync();
            if self.voice_parked.is_empty() {
                self.voice_lost |= lost;
                self.voice_resync_owed = true;
            } else {
                self.voice_lost_after |= lost;
                self.voice_resync_after = true;
            }
        } else {
            self.voice_parked.push_back(sig);
        }
    }

    /// Sends the owed resync, then the parked signals, then the resync owed
    /// after them, while there is room.
    fn flush_voice(&mut self) {
        if self.voice_tx.capacity() == 0 {
            return;
        }
        if self.voice_resync_owed {
            let roster = self.domain.voice_roster();
            let announces = self.domain.voice_keys();
            let lost = self.voice_lost;
            match self.voice_tx.try_send(VoiceSignal::Resync {
                roster,
                announces,
                lost,
            }) {
                Ok(()) => {
                    self.voice_resync_owed = false;
                    self.voice_lost = false;
                }
                Err(TrySendError::Full(_)) => return,
                Err(TrySendError::Closed(_)) => {
                    self.voice_resync_owed = false;
                    self.voice_lost = false;
                    self.voice_parked.clear();
                    self.voice_resync_after = false;
                    self.voice_lost_after = false;
                    return;
                }
            }
        }
        while let Some(sig) = self.voice_parked.pop_front() {
            match self.voice_tx.try_send(sig) {
                Ok(()) => {}
                Err(TrySendError::Full(sig)) => {
                    self.voice_parked.push_front(sig);
                    return;
                }
                Err(TrySendError::Closed(_)) => {
                    self.voice_parked.clear();
                    self.voice_resync_after = false;
                    self.voice_lost_after = false;
                    return;
                }
            }
        }
        if self.voice_resync_after {
            self.voice_resync_after = false;
            self.voice_resync_owed = true;
            self.voice_lost |= std::mem::take(&mut self.voice_lost_after);
            self.flush_voice();
        }
    }

    /// Owes a [`VoiceSignal::Resync`] (not lossy), after the parked signals
    /// when there are any, and sends what has room.
    fn owe_voice_resync(&mut self) {
        if self.stop.is_cancelled() {
            return;
        }
        if self.voice_parked.is_empty() {
            self.voice_resync_owed = true;
        } else {
            self.voice_resync_after = true;
        }
        self.flush_voice();
    }

    /// The `reserve` arm found room in the voice queue.
    fn on_voice_room<T>(&mut self, permit: T) {
        // The slot is released and taken again by the first waiting signal;
        // the session task is the queue's only sender.
        drop(permit);
        self.flush_voice();
    }

    fn set_state(&self, s: ConnectionState) {
        self.state_tx.send_replace(s);
    }

    // ----- main loop -------------------------------------------------------

    async fn run(mut self) -> SessionExit {
        self.show_warm_seed();
        // Panes set before the session started.
        let panes = *self.panes.borrow_and_update();
        self.apply_panes(panes, None);
        let mut wait = Wait::Now;
        loop {
            if self.terminal.is_some() || !self.wait_before_dial(wait).await {
                return self.drain(None).await;
            }
            if let Some((_, deadline)) = self.first_auth
                && Instant::now() >= deadline
            {
                self.terminate(TerminalReason::SignInTimedOut);
                return self.drain(None).await;
            }
            self.attempts = self.attempts.saturating_add(1);
            bump(&self.counters.attempts);
            let attempt = AttemptId(self.attempts);
            self.set_state(ConnectionState::Connecting { attempt });
            // Cancel safety: dropping the dial future closes the half-open
            // connection; nothing is lost.
            let connector = Arc::clone(&self.connector);
            let Some((dialled, redial)) = self.serve_dial(connector.connect()).await else {
                return self.drain(None).await;
            };
            let socket = match dialled {
                Ok(s) => s,
                Err(TransportError::PinRejected(pending)) => {
                    self.set_state(ConnectionState::Paused(pending));
                    if !self.wait_for_cert().await {
                        return self.drain(None).await;
                    }
                    wait = Wait::Now;
                    continue;
                }
                Err(TransportError::Busy { retry_after }) => {
                    // Full: everyone refused was told the same wait.
                    let spread = Duration::from_millis(self.rng.u64(0..=5_000));
                    let d = retry_after.clamp(MIN_BUSY_WAIT, MAX_BUSY_WAIT) + spread;
                    self.extend_first_auth(d);
                    wait = Wait::Busy(d);
                    continue;
                }
                Err(_) => {
                    let d = self.backoff.fail(&mut self.rng);
                    // The network or the user came back while this dial
                    // ran: the next one does not wait.
                    wait = if redial { Wait::Now } else { Wait::For(d) };
                    continue;
                }
            };
            let (end, live) = self.run_attempt(attempt, socket).await;
            match end {
                AttemptEnd::Stopped => return self.drain(Some(live)).await,
                other => {
                    self.end_attempt(live).await;
                    // No frames arrive until the next attempt, and typing
                    // is not replayed: what is shown would never expire.
                    let d = self.domain.clear_typing();
                    self.emit(d);
                    wait = match other {
                        AttemptEnd::Terminal(r) => {
                            self.terminate(r);
                            Wait::Now
                        }
                        AttemptEnd::Busy(d) => Wait::Busy(d),
                        AttemptEnd::Unreadable => {
                            // Never a healthy connection: the wait grows.
                            self.unreadable = true;
                            Wait::Unreadable(self.backoff.fail(&mut self.rng))
                        }
                        AttemptEnd::GapResume => Wait::Now,
                        AttemptEnd::Dropped { healthy } => self.after_drop(healthy),
                        AttemptEnd::Stopped => Wait::Now,
                    };
                }
            }
        }
    }

    fn terminate(&mut self, r: TerminalReason) {
        self.terminal = Some(r);
        self.set_state(ConnectionState::Terminal(r));
    }

    fn after_drop(&mut self, healthy: Option<Duration>) -> Wait {
        if let Some(plan) = self.restart.take() {
            self.restart_recovery = true;
            let now = Instant::now();
            let at = if now > plan.drop_at {
                now + plan.offset
            } else {
                plan.drop_at + plan.offset
            };
            return Wait::Restart(at);
        }
        if healthy.is_some_and(|h| h >= self.cfg.healthy_reset) {
            self.backoff.reset();
        }
        Wait::For(self.backoff.fail(&mut self.rng))
    }

    /// Waits before a dial. Returns `false` when the session stops.
    async fn wait_before_dial(&mut self, wait: Wait) -> bool {
        let (until, shortenable) = match wait {
            Wait::Now => return !self.stop.is_cancelled(),
            Wait::For(d) => {
                let until = Instant::now() + d;
                self.set_state(ConnectionState::Reconnecting {
                    failures: self.backoff.failures(),
                    retry_at: until.into_std(),
                    can_retry_now: true,
                });
                (until, true)
            }
            Wait::Busy(d) => {
                self.set_state(ConnectionState::ServerBusy);
                (Instant::now() + d, false)
            }
            Wait::Unreadable(d) => {
                let until = Instant::now() + d;
                self.set_state(ConnectionState::Unreadable {
                    retry_at: until.into_std(),
                });
                (until, true)
            }
            Wait::Restart(at) => {
                self.set_state(ConnectionState::Reconnecting {
                    failures: self.backoff.failures(),
                    retry_at: at.into_std(),
                    can_retry_now: false,
                });
                (at, false)
            }
        };
        loop {
            // A clone, so the `reserve` arm does not borrow `self`.
            let voice_room = self.voice_tx.clone();
            let backlog = self.voice_backlog();
            let calls_at = self.calls_due();
            // Cancel safety: every arm is cancel-safe (token, sleep,
            // mpsc/watch receive, `Sender::reserve`, which only loses its
            // place in the queue); sends happen in the arm bodies only.
            tokio::select! {
                biased;
                () = self.stop.cancelled() => return false,
                () = sleep_until(until) => return true,
                () = sleep_until(calls_at.unwrap_or(until)), if calls_at.is_some() => {
                    self.calls_tick(None);
                }
                cmd = self.commands.recv() => match cmd {
                    Some(SessionCommand::NetworkUp) if shortenable => {
                        self.wake_next_dial = true;
                        return true;
                    }
                    Some(SessionCommand::Away(away)) => {
                        // Back at the PC: do not sit out the wait.
                        let back = self.user_away && !away;
                        self.handle_command(SessionCommand::Away(away), None);
                        if back && shortenable {
                            return true;
                        }
                    }
                    Some(c) => self.handle_command(c, None),
                    None => return false,
                },
                changed = self.panes.changed(), if self.panes_open => self.on_panes(changed, None),
                Some((ticket, result)) = self.history_rx.recv() => self.finish_fetch(ticket, result, false),
                Some((ticket, result)) = self.page_rx.recv() => self.finish_page(ticket, result),
                Some(done) = self.dm_rx.recv() => self.finish_dm(done),
                Some(read) = self.lists_rx.recv() => self.finish_list_read(read),
                Some(r) = self.act_rx.recv() => self.on_act_result(r),
                permit = voice_room.reserve(), if backlog => self.on_voice_room(permit),
            }
        }
    }

    /// Runs `dial` while commands, pane changes and answers are served as
    /// between dials: it may take as long as the connection limits allow.
    /// Returns its result and whether the network or the user came back
    /// meanwhile; `None` when the session is to stop.
    async fn serve_dial<T>(&mut self, dial: impl Future<Output = T>) -> Option<(T, bool)> {
        tokio::pin!(dial);
        let mut redial = false;
        loop {
            // A clone, so the `reserve` arm does not borrow `self`.
            let voice_room = self.voice_tx.clone();
            let backlog = self.voice_backlog();
            let calls_at = self.calls_due();
            // Cancel safety: `dial` is pinned across turns; every other arm
            // is cancel-safe as in `wait_before_dial`.
            tokio::select! {
                biased;
                () = self.stop.cancelled() => return None,
                r = &mut dial => return Some((r, redial)),
                () = sleep_until(calls_at.unwrap_or_else(Instant::now)), if calls_at.is_some() => {
                    self.calls_tick(None);
                }
                cmd = self.commands.recv() => match cmd {
                    Some(SessionCommand::NetworkUp) => redial = true,
                    Some(SessionCommand::Away(away)) => {
                        // Back at the PC, as in `wait_before_dial`.
                        redial |= self.user_away && !away;
                        self.handle_command(SessionCommand::Away(away), None);
                    }
                    Some(c) => self.handle_command(c, None),
                    None => return None,
                },
                changed = self.panes.changed(), if self.panes_open => self.on_panes(changed, None),
                Some((ticket, result)) = self.history_rx.recv() => self.finish_fetch(ticket, result, false),
                Some((ticket, result)) = self.page_rx.recv() => self.finish_page(ticket, result),
                Some(done) = self.dm_rx.recv() => self.finish_dm(done),
                Some(read) = self.lists_rx.recv() => self.finish_list_read(read),
                Some(r) = self.act_rx.recv() => self.on_act_result(r),
                permit = voice_room.reserve(), if backlog => self.on_voice_room(permit),
            }
        }
    }

    async fn wait_for_cert(&mut self) -> bool {
        loop {
            // A clone, so the `reserve` arm does not borrow `self`.
            let voice_room = self.voice_tx.clone();
            let backlog = self.voice_backlog();
            let calls_at = self.calls_due();
            // Cancel safety: every arm is cancel-safe (token, sleep,
            // mpsc/watch receive, `Sender::reserve`, which only loses its
            // place in the queue); sends happen in the arm bodies only.
            tokio::select! {
                biased;
                () = self.stop.cancelled() => return false,
                () = sleep_until(calls_at.unwrap_or_else(Instant::now)), if calls_at.is_some() => {
                    self.calls_tick(None);
                }
                cmd = self.commands.recv() => match cmd {
                    Some(SessionCommand::ResumeAfterCert) => return true,
                    Some(c) => self.handle_command(c, None),
                    None => return false,
                },
                changed = self.panes.changed(), if self.panes_open => self.on_panes(changed, None),
                Some((ticket, result)) = self.history_rx.recv() => self.finish_fetch(ticket, result, false),
                Some((ticket, result)) = self.page_rx.recv() => self.finish_page(ticket, result),
                Some(done) = self.dm_rx.recv() => self.finish_dm(done),
                Some(read) = self.lists_rx.recv() => self.finish_list_read(read),
                Some(r) = self.act_rx.recv() => self.on_act_result(r),
                permit = voice_room.reserve(), if backlog => self.on_voice_room(permit),
            }
        }
    }

    // ----- one attempt -----------------------------------------------------

    async fn run_attempt(&mut self, attempt: AttemptId, socket: Socket) -> (AttemptEnd, Live) {
        let (reader, writer) = socket;
        let cancel = self.root.child_token();
        let (in_tx, mut in_rx) = mpsc::channel::<Inbound>(READER_QUEUE);
        let (out_tx, out_rx) = mpsc::channel::<Outbound>(WRITER_QUEUE);
        let now = Instant::now();
        let mut ctx = AttemptCtx {
            phase: Phase::AwaitingAuth,
            cseq: CseqTracker::default(),
            base: now,
            last_rx: Arc::new(AtomicU64::new(0)),
            overflow: Arc::new(Notify::new()),
            overflowed: Arc::new(AtomicBool::new(false)),
            writer_failed: Arc::new(Notify::new()),
            auth_deadline: now + self.cfg.auth_reply,
            gap_at: None,
            wake_at: None,
            wake_deadline: None,
            last_tick: now,
            last_tick_wall: self.clock.now_ms(),
            expect_ready: false,
            source_unknown: false,
            asked_from: self.seq.last_seq(),
            replayed: false,
            voice_seqs: HashMap::new(),
        };
        self.marks_held = true;
        let mut tasks = JoinSet::new();
        tasks.spawn(reader_task(
            reader,
            in_tx,
            cancel.clone(),
            ctx.base,
            Arc::clone(&ctx.last_rx),
            Arc::clone(&ctx.overflow),
            Arc::clone(&ctx.overflowed),
        ));
        tasks.spawn(writer_task(
            writer,
            out_rx,
            cancel.clone(),
            Arc::clone(&ctx.writer_failed),
            Arc::clone(&self.leaves_unwritten),
        ));
        let live = Live {
            id: attempt,
            out: out_tx,
            tasks,
            cancel,
        };

        // auth: last_seq is the applied watermark (D-30).
        let auth = Auth {
            token: self.token.clone(),
            last_seq: ctx.asked_from,
            epoch: PROTOCOL_EPOCH,
            active_channel_id: self.subs.panes().main_channel,
            full_state: self.full_state_owed,
            wake: self.wake_next_dial,
            identity_public_key: self.identity_key.clone(),
            features: vec![Auth::FEATURE_VOICE_ROSTER],
        };
        if self.wake_next_dial {
            bump(&self.counters.wake_dials);
        }
        let queued =
            auth_text(&auth).is_some_and(|text| live.out.try_send(Outbound::Secret(text)).is_ok());
        drop(auth);
        if !queued {
            return (AttemptEnd::Dropped { healthy: None }, live);
        }

        let mut heartbeat = interval(self.cfg.heartbeat);
        let mut ws_ping = interval(self.cfg.ws_ping);
        let mut outbox_tick = interval(self.cfg.outbox_tick);
        let far = now + Duration::from_secs(365 * 24 * 3600);

        let end = loop {
            let silence_at = self.silence_deadline(&ctx);
            let auth_at = match ctx.phase {
                Phase::AwaitingAuth => {
                    let first = self.first_auth.map_or(far, |(_, d)| d);
                    Some(ctx.auth_deadline.min(first))
                }
                Phase::Connected(_) => None,
            };
            let connected = matches!(ctx.phase, Phase::Connected(_));
            let outbox_busy = !self.domain.outbox().is_empty();
            // A clone, so the `reserve` arm does not borrow `self`.
            let voice_room = self.voice_tx.clone();
            let backlog = self.voice_backlog();
            let typing_at = self.domain.next_typing_expiry();
            let action_at = self.actions.next_deadline();
            let mark_at = self.domain.next_mark_at().filter(|_| !self.marks_held);
            let calls_at = self.calls_due();
            let presence_at = self.presence.due_at(Instant::now());
            let focus_at = self.thread_focus_at;
            let late_at = self.late_reads.iter().map(|(_, at)| *at).min();
            let restart_ends = self.restart.as_ref().map(|r| r.drop_at + RESTART_GRACE);
            let outbox_at = (connected && !self.outbox_waits_for_clock())
                .then(|| self.domain.outbox_due(Instant::now()))
                .flatten()
                .map(|(at, _)| at);
            let warm_at = self.warm_next.filter(|_| self.warm_sink.is_some());
            // Cancel safety of every arm: CancellationToken::cancelled,
            // Notify::notified, mpsc and watch receives, Interval::tick,
            // sleep_until and Sender::reserve (which only loses its place in
            // the queue) are all cancel-safe; a losing arm loses nothing.
            // No arm sends: frames go to the writer with try_send inside the
            // arm bodies, and deltas to the non-blocking sink.
            tokio::select! {
                biased;
                () = self.stop.cancelled() => break AttemptEnd::Stopped,
                () = ctx.overflow.notified() => {
                    bump(&self.counters.reader_overflows);
                    // Apply what was read, in order; resume from the watermark.
                    if let Some(end) = self.drain_inbound(&mut in_rx, &live, &mut ctx) {
                        break end;
                    }
                    break AttemptEnd::Dropped { healthy: healthy(&ctx) };
                }
                () = ctx.writer_failed.notified() => {
                    break AttemptEnd::Dropped { healthy: healthy(&ctx) };
                }
                msg = in_rx.recv() => {
                    let Some(msg) = msg else {
                        break AttemptEnd::Dropped { healthy: healthy(&ctx) };
                    };
                    if let Some(end) = self.on_inbound(msg, &live, &mut ctx) {
                        break end;
                    }
                }
                cmd = self.commands.recv() => match cmd {
                    Some(SessionCommand::NetworkUp) => {
                        if connected {
                            self.wake(&live, &mut ctx);
                        }
                    }
                    Some(c) => self.handle_command(c, connected.then_some(&live)),
                    None => break AttemptEnd::Stopped,
                },
                changed = self.panes.changed(), if self.panes_open => {
                    self.on_panes(changed, connected.then_some(&live));
                }
                Some((ticket, result)) = self.history_rx.recv() => self.finish_fetch(ticket, result, connected),
                Some((ticket, result)) = self.page_rx.recv() => self.finish_page(ticket, result),
                Some(done) = self.dm_rx.recv() => self.finish_dm(done),
                Some(read) = self.lists_rx.recv() => self.finish_list_read(read),
                Some(r) = self.act_rx.recv() => self.on_act_result(r),
                () = sleep_until(action_at.unwrap_or(far)), if action_at.is_some() => {
                    let late = self.actions.expire(Instant::now());
                    self.recheck_unanswered(late, true);
                }
                () = sleep_until(warm_at.unwrap_or(far)), if warm_at.is_some() => self.save_warm(),
                permit = voice_room.reserve(), if backlog => self.on_voice_room(permit),
                _ = heartbeat.tick() => {
                    let now = Instant::now();
                    let wall = self.clock.now_ms();
                    let mono = now.saturating_duration_since(ctx.last_tick);
                    let wall_elapsed = Duration::from_millis(wall.saturating_sub(ctx.last_tick_wall));
                    ctx.last_tick = now;
                    ctx.last_tick_wall = wall;
                    let suspended = wall_elapsed.saturating_sub(mono) > self.cfg.wake_gap
                        || mono > self.cfg.wake_gap;
                    if connected && suspended {
                        self.wake(&live, &mut ctx);
                    } else if connected && !write(&live, None, &Ping {}) {
                        break AttemptEnd::Dropped { healthy: healthy(&ctx) };
                    }
                }
                _ = ws_ping.tick() => {
                    let _ = live.out.try_send(Outbound::Ping);
                }
                _ = outbox_tick.tick(), if outbox_busy => self.outbox_tick(),
                () = sleep_until(silence_at) => {
                    if Instant::now() >= self.silence_deadline(&ctx) {
                        break AttemptEnd::Dropped { healthy: healthy(&ctx) };
                    }
                }
                () = sleep_until(auth_at.unwrap_or(far)), if auth_at.is_some() => {
                    break AttemptEnd::Dropped { healthy: None };
                }
                // Queued `mark_read`s, at most one batch a second.
                () = sleep_until(mark_at.unwrap_or(far)), if mark_at.is_some() => {
                    self.send_marks(&live);
                }
                () = sleep_until(calls_at.unwrap_or(far)), if calls_at.is_some() => {
                    self.calls_tick(connected.then_some(&live));
                }
                // The viewer's waiting status change, once the budget allows.
                () = sleep_until(presence_at.unwrap_or(far)), if connected && presence_at.is_some() => {
                    self.flush_presence(&live);
                }
                // A `thread_focus` the server had no budget for.
                () = sleep_until(focus_at.unwrap_or(far)), if connected && focus_at.is_some() => {
                    let thread = self.subs.panes().thread;
                    self.sub_action(SubAction::FocusThread(thread), Some(&live));
                }
                () = sleep_until(late_at.unwrap_or(far)), if connected && late_at.is_some() => {
                    self.read_late();
                }
                // The announced drop did not come.
                () = sleep_until(restart_ends.unwrap_or(far)), if restart_ends.is_some() => {
                    if connected {
                        self.set_restart(None, &live);
                    } else {
                        self.restart = None;
                    }
                }
                // The next queued message, once its turn has come.
                () = sleep_until(outbox_at.unwrap_or(far)), if outbox_at.is_some() => {
                    self.flush_outbox(&live);
                }
                // Next typing expiry; `expire_typing` drops every typer due by now,
                // so a past deadline fires once and moves on.
                () = sleep_until(typing_at.unwrap_or(far)), if typing_at.is_some() => {
                    let d = self.domain.expire_typing(Instant::now());
                    self.emit(d);
                }
                () = sleep_until(ctx.gap_at.unwrap_or(far)), if ctx.gap_at.is_some() => {
                    // Apply what was already read before resuming.
                    if let Some(end) = self.drain_inbound(&mut in_rx, &live, &mut ctx) {
                        break end;
                    }
                    break AttemptEnd::GapResume;
                }
            }
        };
        // Frames read before a drop are valid: apply them before the next
        // auth is built (section 4.5 step 2). Not on teardown or terminal.
        if matches!(end, AttemptEnd::Dropped { .. })
            && let Some(e) = self.drain_inbound(&mut in_rx, &live, &mut ctx)
        {
            self.presence.connection_lost(Instant::now());
            self.calls_disconnected();
            return (e, live);
        }
        self.presence.connection_lost(Instant::now());
        self.calls_disconnected();
        (end, live)
    }

    fn drain_inbound(
        &mut self,
        rx: &mut mpsc::Receiver<Inbound>,
        live: &Live,
        ctx: &mut AttemptCtx,
    ) -> Option<AttemptEnd> {
        while let Ok(msg) = rx.try_recv() {
            if let Some(end) = self.on_inbound(msg, live, ctx)
                && !matches!(end, AttemptEnd::Dropped { .. } | AttemptEnd::GapResume)
            {
                return Some(end);
            }
        }
        None
    }

    fn silence_deadline(&self, ctx: &AttemptCtx) -> Instant {
        let last = ctx.base + Duration::from_millis(ctx.last_rx.load(Ordering::Acquire));
        let silence = last + self.cfg.silence;
        match (ctx.wake_at, ctx.wake_deadline) {
            (Some(at), Some(d)) if last <= at => silence.min(d),
            _ => silence,
        }
    }

    /// A suspected wake: ping now, shorten the deadline to 15 s (never
    /// extending one due sooner), and mark the next dials `wake`.
    fn wake(&mut self, live: &Live, ctx: &mut AttemptCtx) {
        let now = Instant::now();
        let _ = write(live, None, &Ping {});
        let d = now + self.cfg.wake_deadline;
        ctx.wake_deadline = Some(ctx.wake_deadline.map_or(d, |old| old.min(d)));
        ctx.wake_at = Some(now);
        self.wake_next_dial = true;
    }

    /// Stops the attempt's tasks and joins them; requests pending on the
    /// attempt fail `Offline` (section 4.5).
    async fn end_attempt(&mut self, mut live: Live) {
        live.cancel.cancel();
        drop(live.out);
        self.pings.clear();
        while live.tasks.join_next().await.is_some() {}
        self.domain.connection_lost();
        // Read again after the reconnect's revalidation.
        let lost = self.actions.connection_lost();
        self.recheck_unanswered(lost, false);
        if let Some((request, _)) = self.outstanding_join.take() {
            self.voice(VoiceSignal::JoinFailed {
                request,
                code: None,
            });
        }
    }

    /// Teardown and terminal path: answers final commands until `Close`.
    /// When `kill` fires it stops waiting, aborts every task it owns and
    /// joins them.
    async fn drain(mut self, live: Option<Live>) -> SessionExit {
        let mut live = live;
        let kill = self.kill.clone();
        while self.close_reply.is_none() {
            // Cancel safety: `cancelled` and `mpsc::Receiver::recv` are
            // cancel-safe.
            let cmd = tokio::select! {
                biased;
                () = kill.cancelled() => break,
                cmd = self.commands.recv() => cmd,
                // A view may still wait for a call that was already running.
                Some(done) = self.dm_rx.recv() => {
                    self.finish_dm(done);
                    continue;
                }
                Some(r) = self.act_rx.recv() => {
                    self.on_act_result(r);
                    continue;
                }
            };
            let Some(cmd) = cmd else {
                break;
            };
            match cmd {
                SessionCommand::VoiceLeave { reply } => {
                    self.queue_leave(live.as_ref(), Some(reply))
                }
                SessionCommand::Close { reply } => self.close_reply = Some(reply),
                // Ending: nothing reads DM results any more.
                SessionCommand::OpenDm { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                SessionCommand::CloseDm { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                SessionCommand::GroupDm { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                SessionCommand::DmRequest { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                SessionCommand::UpdateProfile { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                SessionCommand::Privacy { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                other => self.handle_command(other, None),
            }
        }
        if let Some(save) = self.final_warm_save() {
            // Cancel safety: dropping the save leaves the sink's write to
            // finish on its own.
            tokio::select! {
                biased;
                () = kill.cancelled() => {}
                _ = tokio::time::timeout(crate::warm::WARM_FINAL_SAVE, save) => {}
            }
        }
        if let Some(mut l) = live.take() {
            if !self.marks_held {
                for (channel_id, id) in self.domain.take_last_marks() {
                    write(
                        &l,
                        Some(new_request_id()),
                        &MarkRead {
                            channel_id,
                            message_id: Some(id),
                        },
                    );
                }
            }
            // Graceful close through the writer, then join both tasks. The
            // reader ends with the socket; the writer ends after the close
            // frame.
            let _ = l.out.try_send(Outbound::Close);
            drop(l.out);
            tokio::select! {
                biased;
                () = kill.cancelled() => {}
                _ = l.tasks.join_next() => {}
            }
            l.cancel.cancel();
            join_all(&mut l.tasks, &kill).await;
        }
        self.aux.abort_all();
        join_all(&mut self.aux, &kill).await;
        if self.terminal.is_none() {
            self.set_state(ConnectionState::Closed);
        }
        if let Some(r) = self.close_reply.take() {
            let _ = r.send(());
        }
        SessionExit {
            terminal: self.terminal,
            leave_owed: self.leave_owed || self.leaves_unwritten.load(Ordering::Acquire) > 0,
            aborted: kill.is_cancelled(),
        }
    }

    /// Queues `voice_leave` to the writer, or owes it when the socket is
    /// down. `reply` is answered `Sent` by the writer once the frame is
    /// written; dropped unanswered if it never is.
    fn queue_leave(&mut self, live: Option<&Live>, reply: Option<oneshot::Sender<LeaveOutcome>>) {
        let text = ClientFrame::new(None, &VoiceLeaveRequest {}).to_json().ok();
        let reply = match (live, text) {
            (Some(l), Some(text)) => {
                self.leaves_unwritten.fetch_add(1, Ordering::AcqRel);
                match l.out.try_send(Outbound::Leave { text, reply }) {
                    Ok(()) => return,
                    Err(e) => {
                        self.leaves_unwritten.fetch_sub(1, Ordering::AcqRel);
                        match e.into_inner() {
                            Outbound::Leave { reply, .. } => reply,
                            _ => None,
                        }
                    }
                }
            }
            _ => reply,
        };
        self.leave_owed = true;
        if let Some(r) = reply {
            let _ = r.send(LeaveOutcome::Owed);
        }
    }

    // ----- inbound ---------------------------------------------------------

    fn on_inbound(
        &mut self,
        msg: Inbound,
        live: &Live,
        ctx: &mut AttemptCtx,
    ) -> Option<AttemptEnd> {
        match msg {
            Inbound::Activity => None,
            Inbound::Closed | Inbound::Failed => Some(AttemptEnd::Dropped {
                healthy: healthy(ctx),
            }),
            Inbound::Text(text, _queued) => self.on_frame(&text, live, ctx),
        }
    }

    fn on_frame(&mut self, text: &str, live: &Live, ctx: &mut AttemptCtx) -> Option<AttemptEnd> {
        let Ok(env) = Envelope::parse(text) else {
            // Unreadable: it may have been sequenced. Ask for full state.
            if matches!(ctx.phase, Phase::Connected(_)) {
                bump(&self.counters.decode_failures);
                self.full_state_owed = true;
                self.arm_gap(ctx);
            }
            return None;
        };
        if ctx.phase == Phase::AwaitingAuth {
            return self.on_pre_auth(&env, live, ctx);
        }
        if let Some(seq) = env.seq {
            if ctx.cseq.observe(env.cseq) {
                // The server resyncs a socket after a lost frame anyway;
                // asking for full state makes that explicit.
                bump(&self.counters.cseq_gaps);
                self.full_state_owed = true;
                self.arm_gap(ctx);
            }
            let late = late_voice_frame(&env, seq, ctx);
            if self.seq.check(seq) == SeqVerdict::Duplicate && !late {
                bump(&self.counters.duplicates);
                return None;
            }
            let end = self.dispatch(&env, live, ctx);
            self.seq.applied(seq);
            bump(&self.counters.applied);
            return end;
        }
        self.dispatch(&env, live, ctx)
    }

    fn arm_gap(&mut self, ctx: &mut AttemptCtx) {
        if ctx.gap_at.is_some() {
            return;
        }
        let now = Instant::now();
        if self
            .last_gap
            .is_none_or(|t| now.saturating_duration_since(t) > self.cfg.gap_quiet)
        {
            self.gap_streak = 0;
        }
        self.gap_streak = self.gap_streak.saturating_add(1);
        self.last_gap = Some(now);
        ctx.gap_at = Some(now + gap_delay(&mut self.rng, self.gap_streak, self.cfg.gap_delay_unit));
    }

    fn on_pre_auth(
        &mut self,
        env: &Envelope<'_>,
        live: &Live,
        ctx: &mut AttemptCtx,
    ) -> Option<AttemptEnd> {
        match env.server_type() {
            Some(ServerMsgType::AuthOk) => match env.decode::<AuthOk>() {
                Ok(ok) => {
                    self.on_auth_ok(&ok, live, ctx);
                    None
                }
                Err(_) => {
                    bump(&self.counters.decode_failures);
                    // The server answered and took the account: the sign-in
                    // did not time out.
                    self.first_auth = None;
                    self.full_state_owed = true;
                    Some(AttemptEnd::Unreadable)
                }
            },
            Some(ServerMsgType::AuthError) => {
                let err = env.decode::<AuthError>().ok();
                let reason = match err.as_ref().and_then(|e| {
                    (e.code() == Some(WsErrorCode::ProtocolEpochUnsupported)).then_some(e)
                }) {
                    Some(e) => TerminalReason::EpochUnsupported {
                        client: e.client_epoch.unwrap_or(PROTOCOL_EPOCH),
                        server: e.server_epoch.unwrap_or(0),
                        min: e.min_epoch.unwrap_or(0),
                    },
                    None => TerminalReason::AuthFailed,
                };
                Some(AttemptEnd::Terminal(reason))
            }
            Some(ServerMsgType::Error) => {
                let err = env.decode::<ErrorFrame>().ok()?;
                match err.code() {
                    Some(WsErrorCode::ServerBusy) => {
                        let ms = err
                            .retry_after_ms
                            .unwrap_or_else(|| self.rng.u64(2_500..=5_000));
                        let wait = Duration::from_millis(ms.min(30_000));
                        self.extend_first_auth(wait);
                        Some(AttemptEnd::Busy(wait))
                    }
                    Some(WsErrorCode::SessionReplaced) => {
                        Some(AttemptEnd::Terminal(TerminalReason::SessionReplaced))
                    }
                    Some(WsErrorCode::Banned) => Some(AttemptEnd::Terminal(TerminalReason::Banned)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The server is busy for `wait`: each such refusal restarts the 20 s
    /// deadline of a first sign-in, up to 70 s after its first attempt.
    fn extend_first_auth(&mut self, wait: Duration) {
        if let Some((start, deadline)) = self.first_auth.as_mut() {
            let total = *start + self.cfg.first_auth_total;
            *deadline = (Instant::now() + wait + self.cfg.first_auth).min(total);
        }
    }

    fn on_auth_ok(&mut self, ok: &AuthOk, live: &Live, ctx: &mut AttemptCtx) {
        ctx.phase = Phase::Connected(Instant::now());
        self.first_auth = None;
        self.wake_next_dial = false;
        let name = ok
            .user
            .display_name
            .as_deref()
            .filter(|n| !is_blank(&clean_name(n)))
            .unwrap_or(&ok.user.username);
        self.domain.set_me(Me {
            id: ok.user.id,
            name: clean_name(name),
        });
        let d = self.domain.server_mut().apply_auth_ok(ok);
        self.emit(d);
        self.signal_video_cap();
        ctx.expect_ready = ok.replay_source == ReplaySource::None;
        self.marks_held = ctx.expect_ready;
        ctx.source_unknown = ok.replay_source == ReplaySource::Unknown;
        ctx.replayed = !ctx.expect_ready && !ctx.source_unknown;
        self.replay.auth_ok(!ctx.expect_ready, self.clock.now_ms());
        if ctx.expect_ready {
            // A new seq epoch: watermark 0, duplicate filter cleared.
            self.seq.new_epoch();
        }
        // Only a `ready` that was read settles an owed `full_state`; a
        // replay leaves it owed for the next auth.
        self.full_state_owed |= ctx.expect_ready;
        // After a sign-in that could not be read, this one counts once its
        // `ready` was: the banner would blink away on every try.
        self.unreadable &= ctx.expect_ready;
        if !self.unreadable {
            self.set_connected(live);
        }
        self.presence.signed_in(
            ok.user
                .status
                .as_deref()
                .map(owncord_proto::payloads::UserStatus::from_wire),
        );
        self.show_own_status();
        // Step 5: a leave owed from while the socket was down, or queued to
        // the previous socket and never written, before ready.
        let unwritten = self.leaves_unwritten.swap(0, Ordering::AcqRel) > 0;
        if self.leave_owed || unwritten {
            self.leave_owed = false;
            self.queue_leave(Some(live), None);
        }
        self.post_auth_resends(live, !ctx.expect_ready);
        if !ctx.expect_ready {
            self.revalidate_all(false);
            // A resume gets no `ready`, and a `dm_request` missed while
            // away is not replayed: only the inbox has it (D-135).
            self.start_request_read();
            self.start_block_read();
        }
    }

    /// Section 4.5 step 7, in order: `channel_focus`, `thread_focus`, then
    /// the voice step (handed to the orchestrator through
    /// [`VoiceSignal::Resumed`], which drives `voice_watch` and the E2EE
    /// re-announce through the engine), then the outbox re-sends.
    /// Activity, listening and presence re-sends arrive with their features.
    /// With a full resync the voice step waits for `ready` (the roster comes
    /// with it), so it follows the outbox re-sends in that case.
    fn post_auth_resends(&mut self, live: &Live, voice_now: bool) {
        for a in self.subs.after_auth_ok() {
            self.sub_action(a, Some(live));
        }
        if voice_now {
            self.signal_resumed();
        }
        let now_ms = self.server_now_ms();
        // At the same moment as the check below: the `ready` that follows
        // may correct the clock, and an entry skipped here would then
        // neither be sent nor held.
        self.hold_lapsed(now_ms);
        for id in self.domain.outbox_mut().after_auth_ok(now_ms) {
            self.emit_echo(id);
        }
        self.flush_outbox(live);
    }

    /// Tells the orchestrator when the server's video limit changed.
    fn signal_video_cap(&mut self) {
        let cap = self.domain.server().policies().max_video_bitrate;
        if cap != self.video_cap {
            self.video_cap = cap;
            self.voice(VoiceSignal::VideoCap(cap));
        }
    }

    fn signal_resumed(&mut self) {
        if let Some(me) = self.domain.me().map(|m| m.id) {
            let after_restart = std::mem::take(&mut self.restart_recovery);
            self.voice(VoiceSignal::Resumed { me, after_restart });
        }
    }

    /// Step 8: revalidate stale windows. DMs always arrive, so after a
    /// buffer replay a DM window is fetched only when it has never been;
    /// after a full resync (`full`) every window is, DMs included, because
    /// nothing was replayed.
    fn revalidate_all(&mut self, full: bool) {
        if full {
            self.domain.frames_lost();
        } else {
            self.domain.dms_replayed();
        }
        for w in self.domain.window_keys() {
            if full
                || !self.domain.is_dm(w)
                || self.domain.needs_fetch(w)
                || self.domain.has_anchor(w)
                // Opened or read while the connection was away: nothing
                // else would take the stale mark off it.
                || (self.subs.is_live(w) && self.domain.is_stale(w))
            {
                self.start_fetch(w);
            }
        }
    }

    fn dispatch(
        &mut self,
        env: &Envelope<'_>,
        live: &Live,
        ctx: &mut AttemptCtx,
    ) -> Option<AttemptEnd> {
        let Some(kind) = env.server_type() else {
            bump(&self.counters.unknown_types);
            return None;
        };
        let next = self.rev.next();
        let decoded = match kind {
            ServerMsgType::Ready => decode(env).map(|r: Ready| {
                if std::mem::take(&mut ctx.source_unknown) {
                    self.seq.new_epoch();
                    ctx.expect_ready = true;
                }
                self.seq.settle();
                self.full_state_owed = false;
                if std::mem::take(&mut self.unreadable) {
                    self.set_connected(live);
                }
                self.counters
                    .decode_failures
                    .fetch_add(u64::from(r.skipped()), Ordering::Relaxed);
                let offset = r.server_time_ms.and_then(|t| {
                    i64::try_from(self.clock.now_ms())
                        .ok()
                        .map(|now| t.saturating_sub(now))
                });
                if let Some(offset) = offset {
                    self.replay.server_offset(offset);
                }
                let fills = self.domain.voice_identity_fills();
                let d = self.domain.apply_ready_all(
                    &r.channels,
                    r.capabilities,
                    &r.voice_states,
                    offset,
                    Some(ReadyMembers {
                        members: &r.members,
                        roles: &r.roles,
                        timeouts: r.member_timeouts.as_deref(),
                        activities: r.activities.as_deref(),
                        listening: r.listening.as_deref(),
                    }),
                    Some(&r.dm_channels),
                );
                let mut d = d;
                let wait_until = r
                    .new_member_wait_until
                    .as_deref()
                    .and_then(|t| t.parse::<jiff::Timestamp>().ok())
                    .map(|t| {
                        t.as_millisecond()
                            .saturating_sub(self.domain.clock_offset_ms())
                    });
                let server = self.domain.server_mut();
                d.extend(server.apply_new_member_wait(wait_until));
                d.extend(server.apply_categories(r.categories.as_deref().unwrap_or_default()));
                d.extend(server.apply_ready_pins(r.sidebar_pins.as_ref()));
                d.extend(server.apply_link_cards(r.capabilities.link_previews));
                d.extend(server.apply_threads(r.capabilities.threads));
                d.extend(server.apply_pins_supported(r.capabilities.sidebar_pins));
                d.extend(self.domain.apply_ready_threads(r.threads.as_deref()));
                self.emit(d);
                if !std::mem::replace(&mut self.clock_known, true) {
                    self.remint_outbox();
                }
                // Here the viewer has the status of all their devices
                // together, which hides an Idle: `auth_ok` said theirs.
                if !self.presence.reported()
                    && let Some(me) = self.domain.me().map(|m| m.id)
                    && let Some(status) =
                        r.members.iter().find(|m| m.id == me).and_then(|m| m.status)
                {
                    self.presence.heard(status, Instant::now());
                }
                self.show_own_status();
                self.ready_rooms(&r.voice_channel_sessions);
                self.warm_next
                    .get_or_insert_with(|| Instant::now() + crate::warm::WARM_SAVE_EVERY);
                self.start_list_read();
                self.start_request_read();
                self.start_block_read();
                self.marks_held = false;
                self.send_marks(live);
                // Windows of visible panes survive a ready; repaint them.
                if let Some(me) = self.domain.me().map(|m| m.id) {
                    self.voice(VoiceSignal::Ready {
                        me,
                        roster: r.voice_states.to_vec(),
                        after_restart: self.restart_recovery,
                        complete: r.voice_states.skipped() == 0,
                    });
                }
                self.resignal_refilled(&fills);
                if ctx.expect_ready {
                    ctx.expect_ready = false;
                    self.signal_resumed();
                    self.revalidate_all(true);
                }
            }),
            ServerMsgType::ChatMessage => decode(env).map(|m: ChatMessage| {
                let replay = self.replay.is_replay(&m, self.clock.now_ms());
                // Read first: the acknowledged entry leaves the outbox.
                let mut skipped = match m.client_message_id {
                    Some(id) if self.file_sends.contains_key(&id) => {
                        self.domain.outbox().file_ids(id)
                    }
                    _ => Vec::new(),
                };
                skipped.retain(|id| m.attachments.iter().all(|a| a.id != *id));
                let mut d = if replay {
                    self.domain.apply_replayed_message(&m, next)
                } else {
                    self.domain.apply_chat_message(&m, next)
                };
                d.extend(self.domain.accepted_send(!replay, Instant::now()));
                self.emit(d);
                self.settle_file_sends(&skipped);
                self.send_marks(live);
                self.call_message(m.channel_id, m.user.id);
                if !replay {
                    self.alert(LiveAlert::Message(Arc::new(m)));
                }
            }),
            ServerMsgType::ReadState => decode(env).map(|r: ReadState| {
                if self.actions.read_moved(r.channel_id, r.last_read()) {
                    let d = self.domain.apply_read_state(&r);
                    self.emit(d);
                }
            }),
            ServerMsgType::MentionCount => decode(env).map(|m: MentionCount| {
                let c = m.channel_id;
                // The channel being read keeps no total; its frames are not
                // rises.
                let previous = match self.domain.unread(c) {
                    _ if self.domain.is_reading(c) => None,
                    Some(row) => Some(row.mentions),
                    None => Some(self.alert_memory.untracked_mentions(c, m.count)),
                };
                let d = self.domain.apply_mention_count(c, m.count);
                self.emit(d);
                if let Some(previous) = previous.filter(|p| *p != m.count) {
                    self.alert(LiveAlert::MentionCount {
                        channel: m.channel_id,
                        previous,
                        count: m.count,
                    });
                }
            }),
            ServerMsgType::ChannelActivity => decode(env).map(|a: ChannelActivity| {
                self.counters
                    .decode_failures
                    .fetch_add(u64::from(a.channels.skipped()), Ordering::Relaxed);
                // Judged before the counters take the entries in: an entry
                // at or below the channel's newest known message was seen.
                let domain = &self.domain;
                let fresh: Arc<[ActivityEntry]> = self
                    .alert_memory
                    .fresh_activity(&a.channels, |c| domain.unread(c).map(|r| r.last_message))
                    .into();
                let d = self.domain.apply_channel_activity(&a.channels);
                self.emit(d);
                // The server sends a hint for a channel on screen when the
                // message was stored before the focus took hold.
                for e in a.channels.iter() {
                    let w = WindowKey(e.channel_id);
                    if self.subs.is_live(w) && !self.domain.is_dm(w) {
                        self.domain.hint_activity(w, e.message_id);
                        if self.domain.take_behind(w) {
                            self.start_fetch(w);
                        }
                    }
                }
                if !fresh.is_empty() {
                    self.alert(LiveAlert::Activity(fresh));
                }
            }),
            ServerMsgType::ChatSendOk => decode(env).map(|ok: ChatSendOk| {
                let mut d = self.domain.apply_chat_send_ok(&ok, env.id, next);
                d.extend(self.domain.accepted_send(!ok.deduplicated, Instant::now()));
                self.emit(d);
                self.settle_file_sends(&ok.skipped_attachment_ids);
            }),
            ServerMsgType::ChatEdited => decode(env).map(|e: ChatEdited| {
                let d = self.domain.apply_chat_edited(&e);
                self.emit(d);
                self.actions.edited(e.message_id);
            }),
            ServerMsgType::MessageLinkPreviews => decode(env).map(|f: MessageLinkPreviews| {
                let d = self.domain.apply_message_link_previews(&f);
                self.emit(d);
            }),
            ServerMsgType::ChatDeleted => decode(env).map(|e: ChatDeleted| {
                let d = self.domain.apply_chat_deleted(&e);
                self.emit(d);
                self.reread_dms();
                self.actions.deleted(e.message_id);
            }),
            ServerMsgType::ChatBulkDeleted => decode(env).map(|b: ChatBulkDeleted| {
                let d = self.domain.apply_chat_bulk_deleted(&b);
                self.emit(d);
                self.reread_dms();
                for id in &b.ids {
                    self.actions.deleted(*id);
                }
            }),
            ServerMsgType::ChatPinned => decode(env).map(|p: ChatPinned| {
                let d = self.domain.apply_chat_pinned(&p);
                self.emit(d);
            }),
            ServerMsgType::ReactionUpdate => {
                decode(env).map(|r: ReactionUpdate| self.on_reaction_update(&r))
            }
            ServerMsgType::ThreadChanged => decode(env).map(|t: ThreadChanged| {
                let d = self.domain.apply_thread_changed(&t.thread);
                self.emit(d);
            }),
            ServerMsgType::ThreadDeleted => decode(env).map(|t: ThreadDeleted| {
                for id in self.domain.outbox().ids_where(|c, _| c == t.thread_id) {
                    self.discard(id, Delivery::Discarded);
                }
                let d = self.domain.apply_thread_deleted(&t);
                self.emit(d);
                self.actions.thread_deleted(t.thread_id);
            }),
            ServerMsgType::ThreadCreateOk => decode(env).map(|ok: ThreadCreateOk| {
                let d = self.domain.apply_thread_created(&ok.thread);
                self.emit(d);
                if let Some(r) = env.id {
                    self.actions.answered(r);
                }
            }),
            ServerMsgType::ThreadUpdateOk => decode(env).map(|_: ThreadUpdateOk| {
                if let Some(r) = env.id {
                    self.actions.answered(r);
                }
            }),
            ServerMsgType::ThreadFollowOk => decode(env).map(|ok: ThreadFollowOk| {
                let d = self
                    .domain
                    .apply_thread_following(ok.thread_id, ok.following);
                self.emit(d);
                if let Some(r) = env.id {
                    self.actions.answered(r);
                }
            }),
            ServerMsgType::ThreadFollowUpdate => decode(env).map(|u: ThreadFollowUpdate| {
                let d = self.domain.apply_thread_follow(&u);
                self.emit(d);
            }),
            ServerMsgType::ChannelCreate => decode(env).map(|c: ChannelCreate| {
                let d = self.domain.apply_channel_upsert(&c.0);
                self.emit(d);
            }),
            ServerMsgType::ChannelUpdate => decode(env).map(|c: ChannelUpdate| {
                let d = self.domain.apply_channel_upsert(&c.0);
                self.emit(d);
            }),
            ServerMsgType::DmChannelOpen => decode(env).map(|o: DmChannelOpen| {
                let d = self.domain.apply_dm_open(&o.0);
                self.emit(d);
                self.send_marks(live);
            }),
            ServerMsgType::DmRequest => self.dispatch_dm_request(env),
            ServerMsgType::DmChannelClose => decode(env).map(|c: DmChannelClose| {
                let d = self.domain.apply_dm_close(c.channel_id);
                self.emit(d);
                self.call_dm_closed(c.channel_id);
            }),
            ServerMsgType::ChannelDelete => decode(env).map(|c: ChannelDelete| {
                let d = self.domain.apply_channel_delete(c.id);
                self.emit(d);
            }),
            ServerMsgType::VoiceToken => decode(env).map(|t: VoiceTokenFrame| {
                if self
                    .outstanding_join
                    .is_some_and(|(r, c)| Some(r) == env.id || c == t.channel_id)
                {
                    self.outstanding_join = None;
                }
                self.voice(VoiceSignal::Token {
                    channel: t.channel_id,
                    request: env.id,
                    url: t.url,
                    direct_url: t.direct_url.filter(|u| !u.is_empty()),
                    token: t.token,
                    key_holder: t.is_key_holder,
                });
            }),
            ServerMsgType::VoiceState => decode(env).map(|s: VoiceStateFrame| {
                self.voice_left_behind(&s.0);
                if self.domain.apply_voice_state(&s.0) {
                    self.roster_changed();
                }
                self.actions.voice_state_shown(&s.0);
                self.voice(VoiceSignal::State(s.0));
            }),
            ServerMsgType::VoiceLeave => decode(env).map(|l: VoiceLeft| {
                if self.domain.apply_voice_left(l.channel_id, l.user_id) {
                    self.roster_changed();
                }
                self.actions.voice_left(l.user_id);
                self.voice(VoiceSignal::Left {
                    channel: l.channel_id,
                    user: l.user_id,
                });
            }),
            ServerMsgType::VoiceE2eeAnnounce => decode(env).map(|a: VoiceE2eeAnnounceIn| {
                self.voice_announce(a);
            }),
            ServerMsgType::VoiceE2eeOffer => decode(env).map(|o: VoiceE2eeOfferIn| {
                if o.within_limits() {
                    self.voice(VoiceSignal::Offer(o));
                } else {
                    bump(&self.counters.voice_frames_refused);
                }
            }),
            ServerMsgType::VoiceRoster => decode(env).map(|r: VoiceRosterFrame| {
                // States, then keys (protocol.md `voice_roster`); watch sets
                // have no consumer yet.
                let mut changed = false;
                for s in r.states {
                    self.voice_left_behind(&s);
                    changed |= self.domain.apply_voice_state(&s);
                    self.voice(VoiceSignal::State(s));
                }
                if changed {
                    self.domain.voice_resynced();
                    self.roster_changed();
                }
                for a in r.keys {
                    self.voice_announce(a);
                }
            }),
            ServerMsgType::VoiceMoved => decode(env).map(|m: VoiceMoved| {
                self.voice(VoiceSignal::Moved {
                    to: m.to_channel_id,
                    by: m.by_user_id,
                    afk: m.reason.as_deref() == Some("afk"),
                });
            }),
            ServerMsgType::VoiceSpeaking => decode(env).map(|s: VoiceSpeaking| {
                self.voice(VoiceSignal::Speaking {
                    user: s.user_id,
                    speaking: s.speaking,
                });
            }),
            ServerMsgType::VoiceConfig => decode(env).map(|c: VoiceConfig| {
                self.voice(VoiceSignal::Config {
                    channel: c.channel_id,
                    bitrate: c.bitrate,
                    quality: c.quality,
                });
            }),
            ServerMsgType::VoiceDisconnected => decode(env).map(|d: VoiceDisconnected| {
                self.voice(VoiceSignal::Disconnected {
                    channel: d.channel_id,
                    moved_to_other_device: d.is_moved_to_other_device(),
                });
            }),
            ServerMsgType::MemberJoin => decode(env).map(|j: MemberJoin| {
                let fills = self.domain.voice_identity_fills();
                let d = self.domain.members_mut().apply_join(&j);
                self.emit(d);
                self.resignal_refilled(&fills);
            }),
            ServerMsgType::MemberUpdate => decode(env).map(|u: MemberUpdate| {
                let d = self
                    .domain
                    .members_mut()
                    .apply_role_updates(std::slice::from_ref(&u));
                self.emit(d);
            }),
            ServerMsgType::MemberUpdateBatch => decode(env).map(|b: MemberUpdateBatch| {
                let d = self.domain.members_mut().apply_role_updates(&b.members);
                self.emit(d);
            }),
            ServerMsgType::UserUpdate => decode(env).map(|u: UserUpdate| {
                let fills = self.domain.voice_identity_fills();
                let d = self.domain.apply_user_update(&u);
                self.emit(d);
                self.resignal_refilled(&fills);
            }),
            ServerMsgType::MemberBan => decode(env).map(|b: MemberBan| {
                let d = self.domain.apply_ban(b.user_id);
                self.emit(d);
            }),
            ServerMsgType::Presence => decode(env).map(|p: Presence| {
                let d = self.domain.members_mut().apply_presence(&p);
                self.emit(d);
                self.hear_own_status(std::slice::from_ref(&p));
            }),
            ServerMsgType::PresenceBatch => decode(env).map(|b: PresenceBatch| {
                let d = self
                    .domain
                    .members_mut()
                    .apply_presence_batch(&b.updates, b.full);
                self.emit(d);
                self.hear_own_status(&b.updates);
            }),
            ServerMsgType::Pong => {
                for reply in self.pings.drain(..) {
                    let _ = reply.send(());
                }
                Ok(())
            }
            ServerMsgType::Typing => decode(env).map(|t: Typing| {
                let d = self
                    .domain
                    .apply_typing(t.channel_id, t.user_id, Instant::now());
                self.emit(d);
            }),
            ServerMsgType::RolesUpdate => decode(env).map(|r: RolesUpdate| {
                let d = self.domain.members_mut().set_roles(&r.roles);
                self.emit(d);
            }),
            ServerMsgType::MemberTimeouts => decode(env).map(|t: MemberTimeouts| {
                let d = self.domain.members_mut().set_timeouts(&t.timeouts);
                self.emit(d);
            }),
            k if call_frames::handles(k) => self.dispatch_call_frame(k, env),
            k if server_frames::handles(k) => self.dispatch_server_frame(k, env),
            ServerMsgType::ServerRestart => decode(env).map(|r: ServerRestart| {
                let plan = (r.delay_seconds > 0).then(|| {
                    let spread = Duration::from_millis(u64::from(r.reconnect_spread_ms));
                    RestartPlan {
                        drop_at: Instant::now() + Duration::from_secs(u64::from(r.delay_seconds)),
                        offset: jitter(&mut self.rng, Duration::ZERO, spread),
                        // The frame has no time of its own: right after a
                        // resume it may be about a restart long done.
                        shown: !self.replay.resuming(self.clock.now_ms()),
                    }
                });
                self.set_restart(plan, live);
            }),
            ServerMsgType::Error => match decode::<ErrorFrame>(env) {
                Ok(e) => return self.on_error(&e, env.id),
                Err(e) => Err(e),
            },
            // Known types this step does not model yet are counted and
            // ignored; their lanes add reducers (section 5.5).
            _ => Ok(()),
        };
        if decoded.is_err() {
            // A known frame that fails typed decode: its seq is consumed by
            // the caller, full state is owed, and a gap resume is armed.
            bump(&self.counters.decode_failures);
            if kind == ServerMsgType::Ready {
                // Sent once and without a `seq`: nothing would bring it
                // again on this socket.
                self.full_state_owed = true;
                return Some(AttemptEnd::Unreadable);
            }
            if env.seq.is_some() {
                self.full_state_owed = true;
                self.arm_gap(ctx);
            }
        }
        None
    }

    fn on_error(&mut self, e: &ErrorFrame, request: Option<RequestId>) -> Option<AttemptEnd> {
        let code = e.code();
        match code {
            Some(WsErrorCode::SessionReplaced) => {
                return Some(AttemptEnd::Terminal(TerminalReason::SessionReplaced));
            }
            Some(WsErrorCode::Banned) => return Some(AttemptEnd::Terminal(TerminalReason::Banned)),
            _ => {}
        }
        if let Some(req) = request {
            if self.presence.refused(req, code, Instant::now()) {
                self.show_own_status();
                return None;
            }
            if self.thread_focus_sent == Some(req) {
                // Threads opened faster than the server allows: without the
                // focus the newest one gets no messages, so it asks again.
                if code == Some(WsErrorCode::RateLimited) {
                    let wait = Duration::from_millis(e.retry_after_ms.unwrap_or(1_000));
                    self.thread_focus_at = Some(Instant::now() + wait.min(MAX_THREAD_FOCUS_WAIT));
                }
                return None;
            }
            if let Some((id, channel)) = self.domain.refuse_send(req, code) {
                if code == Some(WsErrorCode::AttachmentsUnavailable)
                    && self.file_sends.contains_key(&id)
                {
                    // Nothing but files, and none of them could be attached:
                    // they go back to the draft instead of a dead row.
                    let skipped = self.domain.outbox().file_ids(id);
                    self.discard(id, Delivery::Answered { skipped });
                    return None;
                }
                let mut d = self.domain.echo_changed(id, channel);
                if code == Some(WsErrorCode::SlowMode) {
                    // The server decides when the next one is allowed.
                    d.extend(self.domain.start_slow_mode(channel, Instant::now()));
                }
                self.emit(d);
                return None;
            }
            if let Some(waits) = self.actions.refused(req, code) {
                if waits == crate::actions::Waits::ThreadCreate
                    && code == Some(WsErrorCode::ThreadExists)
                    && let Some(t) = e.thread_id
                {
                    self.read_thread(t, None);
                }
                if let crate::actions::Waits::Ring(channel) = waits {
                    self.ring_refused(channel, code);
                }
                self.undo_refused(waits);
                return None;
            }
            if self.last_join.take_if(|r| *r == req).is_some() {
                self.outstanding_join = None;
                self.voice(VoiceSignal::JoinFailed { request: req, code });
            }
            if self.camera_frame.take_if(|r| *r == req).is_some() {
                self.voice(VoiceSignal::CameraRefused { request: req, code });
            }
            return None;
        }
        // Older servers send refusals without an id.
        if code == Some(WsErrorCode::VideoLimit)
            && let Some(request) = self.camera_frame.take()
        {
            self.voice(VoiceSignal::CameraRefused { request, code });
        }
        if let (Some((req, _)), Some(c)) = (self.outstanding_join, code)
            && JOIN_REFUSAL_CODES.contains(&c)
        {
            self.outstanding_join = None;
            self.voice(VoiceSignal::JoinFailed {
                request: req,
                code: Some(c),
            });
        }
        None
    }

    // ----- commands --------------------------------------------------------

    fn flush_presence(&mut self, live: &Live) {
        let now = Instant::now();
        let due = self.presence.take_due(now);
        self.show_own_status();
        let Some((waiting, frame)) = due else {
            return;
        };
        let id = new_request_id();
        if write(live, Some(id), &frame) {
            self.presence.sent(id, waiting, frame.status, now);
        } else {
            self.presence.unsent(waiting, now);
        }
    }

    /// The viewer's own entries of a presence frame, for the status rules.
    fn hear_own_status(&mut self, updates: &[Presence]) {
        let Some(me) = self.domain.me().map(|m| m.id) else {
            return;
        };
        for p in updates.iter().filter(|p| p.user_id == me) {
            self.presence.heard(p.status, Instant::now());
        }
        self.show_own_status();
    }

    /// Puts the status this device shows for the viewer in their member
    /// row, where every view reads it.
    fn show_own_status(&mut self) {
        let row = self.domain.me().map(|m| m.id).and_then(|me| {
            let row = self.domain.members().presence(me)?;
            Some((me, crate::rows::PresenceRow::clone(row)))
        });
        if let Some((me, mut row)) = row
            && let Some(own) = self.presence.own()
            && row.status != own
        {
            row.status = own;
            let d = self.domain.members_mut().set_presence(me, row);
            self.emit(d);
        }
        self.calls_changed(Vec::new(), Vec::new());
    }

    fn set_connected(&mut self, live: &Live) {
        let restart_at = self.restart.as_ref().filter(|r| r.shown);
        self.set_state(ConnectionState::Connected {
            attempt: live.id,
            restart_at: restart_at.map(|r| r.drop_at.into_std()),
        });
    }

    /// An announced restart, or its end. The connection stays up until the
    /// server drops it.
    fn set_restart(&mut self, plan: Option<RestartPlan>, live: &Live) {
        self.restart = plan;
        if !self.unreadable {
            self.set_connected(live);
        }
    }

    fn handle_command(&mut self, cmd: SessionCommand, live: Option<&Live>) {
        match cmd {
            SessionCommand::OpenDm { user, reply } => self.start_open_dm(user, reply),
            SessionCommand::GroupDm { op, reply } => self.start_group_dm(op, reply),
            SessionCommand::DmRequest {
                id,
                decision,
                reply,
            } => self.start_decide_request(id, decision, reply),
            SessionCommand::CloseDm { channel, reply } => {
                let dms = Arc::clone(&self.dms);
                self.aux.spawn(async move {
                    let _ = reply.send(dms.close(channel).await);
                });
            }
            SessionCommand::UpdateProfile { changes, reply } => {
                let username = self
                    .domain
                    .me()
                    .and_then(|me| self.domain.members().get(me.id))
                    .map(|row| row.username.to_string());
                let Some(username) = username else {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                    return;
                };
                let source = Arc::clone(&self.profile_source);
                self.aux.spawn(async move {
                    let edit = crate::profile_api::ProfileEdit { username, changes };
                    let _ = reply.send(source.update_profile(edit).await);
                });
            }
            SessionCommand::Privacy { call, reply } => self.start_privacy(call, reply),
            SessionCommand::SetPresence(update) => {
                self.presence.set(update);
                self.show_own_status();
                if let Some(l) = live {
                    self.flush_presence(l);
                }
            }
            SessionCommand::Away(away) => {
                self.user_away = away;
                if self.presence.away(away) {
                    self.show_own_status();
                    if let Some(l) = live {
                        self.flush_presence(l);
                    }
                }
            }
            SessionCommand::Send {
                request,
                channel,
                content,
                replying,
                files,
                reply,
            } => {
                let floor = self.domain.capabilities().message_retry_floor_ms;
                let millis = self.server_now_ms().max(floor);
                let random = random_bytes();
                if self.domain.outbox().is_full(&content) {
                    self.discard_unreachable_sends();
                }
                let outbox = self.domain.outbox_mut();
                let result = match &files {
                    None => outbox.enqueue_reply(channel, &content, replying, millis, random),
                    Some(f) => outbox.enqueue_held(
                        channel,
                        &content,
                        replying,
                        Arc::clone(&f.shown),
                        millis,
                        random,
                    ),
                };
                if let Ok(id) = result {
                    if let Some(f) = files {
                        self.file_sends.insert(id, f.settled);
                    }
                    let d = self.domain.echo_appended(id, channel);
                    self.emit(d);
                    // Sending from deep in history shows the present. Offline,
                    // the reconnect's revalidation does that.
                    let w = WindowKey(channel);
                    let jumping = self.domain.clear_anchor(w).map(|d| self.emit(d)).is_some();
                    if live.is_some() && (jumping || self.domain.is_detached(w)) {
                        self.start_fetch(w);
                    }
                    if let Some(l) = live {
                        self.domain.outbox_mut().owe(id, Some(request));
                        self.flush_outbox(l);
                    }
                }
                let _ = reply.send(result);
            }
            SessionCommand::FilesReady {
                id,
                files,
                until_ms,
            } => {
                let until = self.to_server_ms(until_ms);
                if self.domain.outbox_mut().release(id, files, until) {
                    self.emit_echo(id);
                    if let Some(l) = live {
                        self.domain.outbox_mut().owe(id, None);
                        self.flush_outbox(l);
                    }
                }
            }
            SessionCommand::FilesHeld { id, failed } => {
                if self.domain.outbox_mut().set_held(id, failed) {
                    self.emit_echo(id);
                }
            }
            SessionCommand::Retry { id, reply } => {
                let result = self.domain.outbox_mut().retry(id);
                if result.is_ok() {
                    self.emit_echo(id);
                    if let Some(l) = live {
                        self.domain.outbox_mut().owe(id, None);
                        self.flush_outbox(l);
                    }
                }
                let _ = reply.send(result);
            }
            SessionCommand::Discard { id } => self.discard(id, Delivery::Discarded),
            SessionCommand::MarkRead { channels } => {
                let read = channels
                    .into_iter()
                    .filter_map(|c| self.domain.mark_read(c))
                    .collect();
                self.emit(read);
                if let Some(l) = live {
                    self.send_marks(l);
                }
            }
            SessionCommand::Typing { channel } => {
                let now = Instant::now();
                let refused = self
                    .domain
                    .channel_row(channel)
                    .is_some_and(|c| c.can_send == Some(false));
                if let Some(l) = live
                    && !refused
                    && self.typing_out.due(channel, now)
                    && write(
                        l,
                        None,
                        &TypingStart {
                            channel_id: channel,
                        },
                    )
                {
                    self.typing_out.sent(channel, now);
                }
            }
            SessionCommand::ReadRequests => self.start_request_read(),
            SessionCommand::VoiceJoin {
                request,
                channel,
                user_initiated,
                password,
            } => {
                let join = VoiceJoin {
                    channel_id: channel,
                    user_initiated,
                    password,
                };
                if live.is_some_and(|l| write(l, Some(request), &join)) {
                    self.outstanding_join = Some((request, channel));
                    self.last_join = Some(request);
                } else {
                    self.voice(VoiceSignal::JoinFailed {
                        request,
                        code: None,
                    });
                }
            }
            SessionCommand::VoiceLeave { reply } => self.queue_leave(live, Some(reply)),
            SessionCommand::VoiceResync => self.owe_voice_resync(),
            SessionCommand::Ping { reply } => {
                if let Some(live) = live
                    && self.pings.len() < MAX_PINGS
                    && write(live, None, &Ping {})
                {
                    self.pings.push(reply);
                }
            }
            // Offline, pages wait: the reconnect revalidates every window.
            SessionCommand::LoadOlder { window } if live.is_some() => {
                if self.domain.first_read_failed(window) {
                    self.start_fetch(window);
                } else {
                    self.start_page(window, PageDir::Older);
                }
            }
            SessionCommand::LoadNewer { window } if live.is_some() => {
                self.start_page(window, PageDir::Newer);
            }
            SessionCommand::LoadOlder { .. } | SessionCommand::LoadNewer { .. } => {}
            SessionCommand::ReleaseHistory { window } => {
                let d = self.domain.release_history(window);
                self.emit(d);
            }
            SessionCommand::Seen { channel, message } => {
                let d = self.domain.seen(channel, message);
                self.emit(d.into_iter().collect());
                if let Some(l) = live {
                    self.send_marks(l);
                }
            }
            SessionCommand::JumpToPresent { window } => {
                let jumping = self
                    .domain
                    .clear_anchor(window)
                    .map(|d| self.emit(d))
                    .is_some();
                if live.is_some() && (jumping || self.domain.is_detached(window)) {
                    self.start_fetch(window);
                }
            }
            SessionCommand::JumpToMessage { window, message } => {
                match self.domain.jump_to(window, message) {
                    JumpStart::Answered(d) => self.emit(d),
                    JumpStart::Fetch(d) => {
                        self.emit(d);
                        if live.is_some() {
                            self.start_fetch(window);
                        }
                    }
                    JumpStart::Pending => {}
                }
            }
            SessionCommand::VoiceFrame(frame) => {
                let sent = live.is_some_and(|l| match &frame {
                    // An id, so an error answering the frame is never
                    // read as an id-less join refusal.
                    VoiceFrame::Announce(a) => write(l, Some(new_request_id()), a),
                    VoiceFrame::Offer(o) => write(l, Some(new_request_id()), o),
                    VoiceFrame::Speak(s) => write(l, Some(new_request_id()), s),
                    VoiceFrame::Watch(w) => write(l, Some(new_request_id()), w),
                    VoiceFrame::Mute(m) => write(l, Some(new_request_id()), m),
                    VoiceFrame::Deafen(d) => write(l, Some(new_request_id()), d),
                    VoiceFrame::Camera { request, camera } => {
                        self.camera_frame = Some(*request);
                        write(l, Some(*request), camera)
                    }
                    VoiceFrame::RefreshToken(r) => write(l, Some(new_request_id()), r),
                });
                if !sent {
                    bump(&self.counters.voice_frames_unsent);
                }
            }
            SessionCommand::Act {
                request,
                channel,
                message,
                action,
                reply,
            } => self.act(live, request, channel, message, action, reply),
            SessionCommand::LoadPins { channel, reply } => self.load_pins(channel, reply),
            SessionCommand::LoadMessage {
                channel,
                message,
                reply,
            } => self.load_message(channel, message, reply),
            SessionCommand::LoadReactionUsers {
                channel,
                message,
                emoji,
                reply,
            } => self.load_reaction_users(channel, message, &emoji, reply),
            SessionCommand::CallAct {
                request,
                action,
                reply,
            } => self.call_act(live, request, action, reply),
            SessionCommand::AloneIn { channel, reply } => {
                let _ = reply.send(self.alone_in(channel));
            }
            SessionCommand::ThreadAct {
                request,
                action,
                reply,
            } => self.thread_act(live, request, action, reply),
            SessionCommand::SetSidebarPin {
                request,
                channel,
                pinned,
                reply,
            } => self.set_sidebar_pin(live, request, channel, pinned, reply),
            SessionCommand::LoadThread { thread, reply } => self.read_thread(thread, Some(reply)),
            SessionCommand::LoadThreads {
                channel,
                query,
                reply,
            } => self.load_threads(channel, query, reply),
            SessionCommand::MarkServerRead => {
                let d = self.domain.mark_channels_read();
                self.emit(d);
                if let Some(l) = live {
                    self.send_marks(l);
                }
            }
            SessionCommand::NetworkUp | SessionCommand::ResumeAfterCert => {}
            SessionCommand::Close { reply } => {
                self.close_reply = Some(reply);
                self.stop.cancel();
            }
        }
    }

    /// Whether the first `ready` is still due: a message minted from a wrong
    /// PC clock gets its id again once it arrives, so none is written before.
    fn outbox_waits_for_clock(&self) -> bool {
        self.marks_held && !self.clock_known
    }

    /// The first `ready`: with a PC clock far off the server's, messages not
    /// written yet get ids the server takes.
    fn remint_outbox(&mut self) {
        if self.domain.clock_offset_ms().unsigned_abs() <= CLOCK_SLACK_MS {
            return;
        }
        let floor = self.domain.capabilities().message_retry_floor_ms;
        let millis = self.server_now_ms().max(floor);
        for (old, new, channel) in self.domain.outbox_mut().remint(millis, random_bytes) {
            self.emit(vec![DeltaKind::MessageRemoved {
                window: WindowKey(channel),
                key: MessageKey::Local(old),
            }]);
            let d = self.domain.echo_appended(new, channel);
            self.emit(d);
        }
    }

    /// Writes every outbox entry whose turn it is.
    fn flush_outbox(&mut self, live: &Live) {
        if self.outbox_waits_for_clock() {
            return;
        }
        let now = Instant::now();
        while let Some((_, id)) = self.domain.outbox_due(now).filter(|(at, _)| *at <= now) {
            let request = self
                .domain
                .outbox_mut()
                .take_request(id)
                .unwrap_or_else(new_request_id);
            let Some(frame) = self.domain.outbox_mut().frame_for(id, request, now) else {
                return;
            };
            // A full writer queue leaves the entry for the next auth_ok.
            if write(live, Some(request), &frame) {
                self.domain.outbox_mut().note_sent(id);
            }
        }
    }

    /// `ms` of this device's clock on the server's clock.
    fn to_server_ms(&self, ms: u64) -> u64 {
        let ms = i64::try_from(ms).unwrap_or(i64::MAX);
        u64::try_from(ms.saturating_add(self.domain.clock_offset_ms())).unwrap_or(0)
    }

    fn server_now_ms(&self) -> u64 {
        self.to_server_ms(self.clock.now_ms())
    }

    /// Takes an entry out of the outbox and its echo off the screen; its
    /// files learn `why`.
    fn discard(&mut self, id: ClientMessageId, why: Delivery) {
        let channel = self.domain.outbox_channel(id);
        if self.domain.outbox_mut().discard(id)
            && let Some(c) = channel
        {
            self.emit(vec![DeltaKind::MessageRemoved {
                window: WindowKey(c),
                key: MessageKey::Local(id),
            }]);
        }
        if let Some(settled) = self.file_sends.remove(&id) {
            let _ = settled.try_send(why);
        }
    }

    /// Makes room in a full outbox: drops the failed messages of channels
    /// the session does not have, which no view can show or discard. Until
    /// then they are kept, since a channel the user lost sight of can come
    /// back.
    fn discard_unreachable_sends(&mut self) {
        if !self.clock_known {
            return;
        }
        let ids = self
            .domain
            .outbox()
            .ids_where(|c, failed| failed && !self.domain.has_conversation(c));
        for id in ids {
            self.discard(id, Delivery::Discarded);
        }
    }

    /// Tells every message with files that just left the outbox which of
    /// them were `skipped`. Called after each frame that acknowledges.
    fn settle_file_sends(&mut self, skipped: &[String]) {
        let outbox = self.domain.outbox();
        let done: Vec<ClientMessageId> = self
            .file_sends
            .keys()
            .copied()
            .filter(|id| !outbox.contains(*id))
            .collect();
        for id in done {
            if let Some(settled) = self.file_sends.remove(&id) {
                let _ = settled.try_send(Delivery::Answered {
                    skipped: skipped.to_vec(),
                });
            }
        }
    }

    /// An outbox entry's shown state changed.
    fn emit_echo(&mut self, id: ClientMessageId) {
        if let Some(channel) = self.domain.outbox_channel(id) {
            let d = self.domain.echo_changed(id, channel);
            self.emit(d);
        }
    }

    fn outbox_tick(&mut self) {
        let now = Instant::now();
        let now_ms = self.server_now_ms();
        let window = self
            .domain
            .capabilities()
            .message_retry_window_seconds
            .map_or(MAX_RETRY_WINDOW, Duration::from_secs);
        let changed = self.domain.outbox_mut().expire(now, now_ms, window);
        for id in changed {
            self.emit_echo(id);
        }
        self.hold_lapsed(now_ms);
    }

    /// Holds the entries whose uploads may be gone, and asks for new ones.
    fn hold_lapsed(&mut self, now_ms: u64) {
        for id in self.domain.outbox_mut().hold_lapsed(now_ms) {
            self.emit_echo(id);
            if let Some(settled) = self.file_sends.get(&id) {
                let _ = settled.try_send(Delivery::Lapsed);
            }
        }
    }

    // ----- subscriptions and history ---------------------------------------

    /// A `changed` result of the panes watch.
    fn on_panes(&mut self, changed: Result<(), watch::error::RecvError>, live: Option<&Live>) {
        if changed.is_err() {
            self.panes_open = false;
            return;
        }
        let p = *self.panes.borrow_and_update();
        self.apply_panes(p, live);
    }

    fn apply_panes(&mut self, panes: VisiblePanes, live: Option<&Live>) {
        if panes.session_id.is_some_and(|s| s != self.id) {
            // Another server is on screen: this one keeps its subscriptions
            // but nothing of it is being read, and it holds no messages
            // (section 4.9).
            self.domain.close_windows();
            let p = self.subs.panes();
            let read = ReadPanes {
                reading: [None, None, None],
                live: [p.main_channel, p.thread, p.open_dm],
            };
            let d = self.domain.set_read_panes(read);
            self.emit(d);
            return;
        }
        if panes.session_id == Some(self.id) && panes.main_channel.is_some() {
            self.last_main = panes.main_channel;
        }
        for a in self.subs.update(panes, live.is_some()) {
            self.sub_action(a, live);
        }
        let read = ReadPanes {
            reading: [
                panes.main_channel.filter(|_| panes.main_at_bottom),
                panes.open_dm.filter(|_| panes.dm_at_bottom),
                panes.thread.filter(|_| panes.thread_at_bottom),
            ]
            .map(|c| c.filter(|_| panes.window_focused)),
            live: [panes.main_channel, panes.thread, panes.open_dm],
        };
        let d = self.domain.set_read_panes(read);
        self.emit(d);
        if let Some(l) = live {
            self.send_marks(l);
        }
    }

    /// Sends the `mark_read`s that are due.
    fn send_marks(&mut self, live: &Live) {
        if self.marks_held {
            return;
        }
        for (channel_id, id) in self.domain.take_marks(Instant::now()) {
            let sent = write(
                live,
                Some(new_request_id()),
                &MarkRead {
                    channel_id,
                    message_id: Some(id),
                },
            );
            if !sent {
                self.domain.requeue_mark(channel_id, id);
            }
        }
    }

    fn sub_action(&mut self, a: SubAction, live: Option<&Live>) {
        match a {
            SubAction::FocusChannel(c) => {
                if let Some(l) = live {
                    let _ = write(
                        l,
                        Some(new_request_id()),
                        &ChannelFocus {
                            channel_id: c,
                            read: false,
                        },
                    );
                    self.read_again_later(WindowKey(c));
                }
            }
            SubAction::FocusThread(t) => {
                self.thread_focus_at = None;
                if let Some(l) = live {
                    let id = new_request_id();
                    self.thread_focus_sent = Some(id);
                    let _ = write(l, Some(id), &ThreadFocus { thread_id: t });
                    if let Some(t) = t {
                        self.read_again_later(WindowKey(t));
                    }
                }
            }
            SubAction::MarkStale(w) => {
                let p = self.subs.panes();
                let visible: Vec<WindowKey> = [p.main_channel, p.thread, p.open_dm]
                    .into_iter()
                    .flatten()
                    .map(WindowKey)
                    .collect();
                let d = self.domain.mark_stale(w, &visible);
                self.emit(d);
            }
            SubAction::Revalidate { window, dm } => {
                self.domain.open_window(window, dm);
                // Paint from cache with a stale marker, then revalidate.
                let snap = self.domain.snapshot_with_edges(window, self.rev.next());
                self.emit(snap);
                if live.is_some() {
                    self.start_fetch(window);
                }
            }
        }
    }

    /// Reads the DM list again when a delete left a row without its last
    /// line, one read at a time.
    fn reread_dms(&mut self) {
        if self.rereading_dms || !self.domain.take_dm_list_stale() {
            return;
        }
        self.rereading_dms = true;
        let dms = Arc::clone(&self.dms);
        let tx = self.dm_tx.clone();
        let closes = self.domain.dm_closes();
        self.aux.spawn(async move {
            let mut list = dms.list().await;
            for delay in FETCH_RETRY_DELAYS {
                if !list.as_ref().is_err_and(|e| e.is_retryable()) {
                    break;
                }
                tokio::time::sleep(delay).await;
                list = dms.list().await;
            }
            let _ = tx.send(DmDone::Reread(list, closes)).await;
        });
    }

    fn start_open_dm(
        &mut self,
        user: UserId,
        reply: oneshot::Sender<Result<ChannelId, crate::error::ApiError>>,
    ) {
        let dms = Arc::clone(&self.dms);
        let tx = self.dm_tx.clone();
        let closes = self.domain.dm_closes();
        self.aux.spawn(async move {
            let channel = match dms.open(user).await {
                Ok(r) => r.channel_id,
                Err(e) => {
                    let _ = reply.send(Err(e));
                    return;
                }
            };
            // The list is read after the open, so it holds the DM. The open
            // sends the caller no frame (G-400), so a read that still fails
            // after the retries answers with its error: the DM would
            // otherwise stay missing until the next `ready`.
            let mut list = dms.list().await;
            for delay in FETCH_RETRY_DELAYS {
                if !list.as_ref().is_err_and(|e| e.is_retryable()) {
                    break;
                }
                tokio::time::sleep(delay).await;
                list = dms.list().await;
            }
            // A separate task may wait for room; the session never does.
            let _ = tx
                .send(DmDone::Opened(DmOpened {
                    channel,
                    list,
                    closes,
                    reply,
                }))
                .await;
        });
    }

    fn start_group_dm(
        &mut self,
        op: GroupDmOp,
        reply: oneshot::Sender<Result<ChannelId, crate::error::ApiError>>,
    ) {
        let dms = Arc::clone(&self.dms);
        let tx = self.dm_tx.clone();
        let marks = self.domain.dm_marks();
        self.aux.spawn(async move {
            let done = match op {
                GroupDmOp::Create { recipients, name } => dms
                    .create_group(recipients, name)
                    .await
                    .map(|s| (s.channel_id, Some(s))),
                GroupDmOp::Rename { channel, name } => {
                    dms.rename_group(channel, name).await.map(|s| (channel, s))
                }
                GroupDmOp::AddMembers { channel, users } => {
                    dms.add_members(channel, users).await.map(|s| (channel, s))
                }
                GroupDmOp::RemoveMember { channel, user } => dms
                    .remove_member(channel, user)
                    .await
                    .map(|()| (channel, None)),
                GroupDmOp::TransferOwner { channel, user } => dms
                    .transfer_owner(channel, user)
                    .await
                    .map(|s| (channel, s)),
                GroupDmOp::RemoveIcon { channel } => {
                    dms.remove_icon(channel).await.map(|s| (channel, s))
                }
            };
            match done {
                Ok((channel, summary)) => {
                    // A separate task may wait for room; the session never does.
                    let _ = tx
                        .send(DmDone::Group(Box::new(GroupDone {
                            channel,
                            marks,
                            summary,
                            reply,
                        })))
                        .await;
                }
                Err(e) => {
                    let _ = reply.send(Err(e));
                }
            }
        });
    }

    fn finish_dm(&mut self, done: DmDone) {
        match done {
            DmDone::Opened(opened) => self.finish_open_dm(opened),
            DmDone::Reread(list, closes) => {
                self.rereading_dms = false;
                match list {
                    Ok(list) => {
                        let d = self.domain.apply_dm_list(&list.dm_channels, closes);
                        self.emit(d);
                    }
                    Err(e) => tracing::debug!(error = %e, "the DM list was not read again"),
                }
                self.reread_dms();
            }
            DmDone::RequestRead(r) => self.finish_request_read(*r),
            DmDone::RequestDecided(r) => self.finish_request_decided(*r),
            DmDone::BlocksRead(r) => self.finish_block_read(*r),
            DmDone::BlockWritten(w) => self.finish_block_written(*w),
            DmDone::Group(g) => {
                if let Some(summary) = &g.summary {
                    let d = self.domain.apply_dm_reply(summary, g.marks);
                    self.emit(d);
                }
                let _ = g.reply.send(Ok(g.channel));
            }
        }
    }

    fn finish_open_dm(&mut self, opened: DmOpened) {
        match opened.list {
            Ok(list) => {
                let d = self.domain.apply_dm_list(&list.dm_channels, opened.closes);
                self.emit(d);
                let _ = opened.reply.send(Ok(opened.channel));
            }
            Err(e) => {
                let _ = opened.reply.send(Err(e));
            }
        }
    }

    fn start_fetch(&mut self, w: WindowKey) {
        self.fetch(w, false);
    }

    fn fetch(&mut self, w: WindowKey, repeat: bool) {
        let edges = self.domain.history_edges(w);
        let Some(mut ticket) = self.domain.begin_fetch(w) else {
            return;
        };
        ticket.repeat = repeat;
        // A page in flight is dropped: its `Loading` edge went back.
        if self.domain.history_edges(w) != edges
            && let Some(d) = self.domain.edges_delta(w)
        {
            self.emit(vec![d]);
        }
        let history = Arc::clone(&self.history);
        let tx = self.history_tx.clone();
        let anchor = ticket.anchor;
        let gap_from = ticket.gap_from;
        let recheck = ticket
            .recheck_from
            .map(|floor| (floor, ticket.held.div_ceil(PAGE_LIMIT as usize)));
        let task = self.aux.spawn(async move {
            let read = || async {
                match anchor {
                    Some(m) => history.around(w.0, m).await.map(FetchReply::Around),
                    None => fetch_window(history.as_ref(), w.0, gap_from, recheck)
                        .await
                        .map(FetchReply::Tail),
                }
            };
            let mut result = read().await;
            for delay in FETCH_RETRY_DELAYS {
                if !result.as_ref().is_err_and(|e| e.is_retryable()) {
                    break;
                }
                tokio::time::sleep(delay).await;
                result = read().await;
            }
            // A separate task may wait for room; the session never does.
            let _ = tx.send((ticket, result)).await;
        });
        // The older fetch's result would be ignored: stop it, and the page
        // in flight, whose generation `begin_fetch` just moved on.
        if let Some((_, old)) = self.fetches.insert(w, (ticket.generation, task)) {
            old.abort();
        }
        if let Some((_, page)) = self.pages.remove(&w) {
            page.abort();
        }
    }

    fn read_again_later(&mut self, w: WindowKey) {
        self.late_reads.retain(|(k, _)| *k != w);
        self.late_reads.push((w, Instant::now() + LATE_READ_AFTER));
    }

    /// The second reads that are due, for windows still on screen whose first
    /// read landed. A read, page or send in flight is left to finish first:
    /// history could name a send before its answer does.
    fn read_late(&mut self) {
        let now = Instant::now();
        let panes = self.subs.panes();
        let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.late_reads)
            .into_iter()
            .partition(|(_, at)| *at <= now);
        self.late_reads = waiting;
        for (w, _) in due {
            if ![panes.main_channel, panes.thread].contains(&Some(w.0)) {
                continue;
            }
            if self.fetches.contains_key(&w)
                || self.pages.contains_key(&w)
                || self.domain.outbox().awaiting(w.0)
            {
                self.read_again_later(w);
            } else if !self.domain.needs_fetch(w) && !self.domain.is_detached(w) {
                self.fetch(w, true);
            }
        }
    }

    fn start_page(&mut self, w: WindowKey, dir: PageDir) {
        let Some((ticket, edges)) = self.domain.begin_page(w, dir) else {
            return;
        };
        self.emit(edges);
        let history = Arc::clone(&self.history);
        let tx = self.page_tx.clone();
        let query = match dir {
            PageDir::Older => HistoryQuery::Before(ticket.from),
            PageDir::Newer => HistoryQuery::After(ticket.from),
        };
        // One request, no retries: a failed page leaves the edge `Failed`
        // and the view asks again.
        let task = self.aux.spawn(async move {
            let result = history.fetch(w.0, query).await;
            // A separate task may wait for room; the session never does.
            let _ = tx.send((ticket, result)).await;
        });
        if let Some((_, old)) = self.pages.insert(w, (ticket.generation, task)) {
            old.abort();
        }
    }

    fn finish_page(
        &mut self,
        ticket: PageTicket,
        result: Result<MessagePage, crate::error::ApiError>,
    ) {
        if self
            .pages
            .get(&ticket.window)
            .is_some_and(|(generation, _)| *generation == ticket.generation)
        {
            self.pages.remove(&ticket.window);
        }
        if let Ok(page) = &result {
            self.learn_page_threads(&page.messages, ticket.threads_from);
        }
        let out = self
            .domain
            .finish_page(ticket, result.as_ref().map_err(|_| ()));
        self.emit(out.deltas);
        if out.revalidate {
            self.start_fetch(ticket.window);
        }
        self.start_rechecks();
        while self.aux.try_join_next().is_some() {}
    }

    fn finish_fetch(
        &mut self,
        ticket: FetchTicket,
        result: Result<FetchReply, crate::error::ApiError>,
        online: bool,
    ) {
        if self
            .fetches
            .get(&ticket.window)
            .is_some_and(|(generation, _)| *generation == ticket.generation)
        {
            self.fetches.remove(&ticket.window);
        }
        let live = self.subs.is_live(ticket.window) || self.domain.is_dm(ticket.window);
        match result {
            Ok(FetchReply::Tail(fetched)) => {
                for page in &fetched.pages {
                    self.learn_page_threads(&page.messages, ticket.threads_from);
                }
                let next = self.rev.next();
                let d = self.domain.finish_fetch(
                    ticket,
                    &fetched.pages,
                    fetched.contiguous,
                    live,
                    next,
                );
                self.emit(d);
                self.start_rechecks();
                if !online {
                    self.domain.connection_lost();
                } else if self.domain.take_behind(ticket.window) {
                    self.start_fetch(ticket.window);
                }
            }
            Ok(FetchReply::Around(page)) => {
                self.learn_page_threads(&page.messages, ticket.threads_from);
                let next = self.rev.next();
                let out = self.domain.finish_around(ticket, &page, live, next);
                self.emit(out.deltas);
                if out.revalidate {
                    self.start_fetch(ticket.window);
                }
                self.start_rechecks();
                if !online {
                    self.domain.connection_lost();
                } else if self.domain.take_behind(ticket.window) {
                    self.start_fetch(ticket.window);
                }
            }
            Err(_) if ticket.anchor.is_some() && !online => {
                // The connection is gone: the jump stays owed and the
                // reconnect's revalidation reads around it again.
                self.domain.park_around(ticket);
            }
            Err(e) if ticket.anchor.is_some() => {
                // The jump is answered; the window reads its
                // newest page instead, so it is not left stale.
                if let Some(d) = self.domain.fail_around(ticket, e.status() == Some(404)) {
                    self.emit(d);
                    if online {
                        self.start_fetch(ticket.window);
                    }
                }
            }
            Err(_) => {
                let d = self.domain.fail_fetch(ticket, online);
                self.emit(d.into_iter().collect());
            }
        }
        // Reap finished and aborted fetch tasks so the set stays small.
        while self.aux.try_join_next().is_some() {}
    }
}

fn healthy(ctx: &AttemptCtx) -> Option<Duration> {
    match ctx.phase {
        Phase::Connected(since) => Some(Instant::now().saturating_duration_since(since)),
        Phase::AwaitingAuth => None,
    }
}

fn decode<T: ServerPayload>(env: &Envelope<'_>) -> Result<T, owncord_proto::DecodeError> {
    env.decode::<T>()
}

/// Serialises and queues a frame without waiting. `false` when the writer
/// queue is full or gone.
/// Whether `env` is a voice change the server replayed out of order: after a
/// resume it sends those of the user's own room last, under their old `seq`.
/// One is news when it came after what this attempt asked from and after the
/// last voice frame of the same user. Notes every voice frame it sees.
fn late_voice_frame(env: &Envelope<'_>, seq: u64, ctx: &mut AttemptCtx) -> bool {
    let user = match env.server_type() {
        Some(ServerMsgType::VoiceState) => env.decode().map(|s: VoiceStateFrame| s.0.user_id),
        Some(ServerMsgType::VoiceLeave) => env.decode().map(|l: VoiceLeft| l.user_id),
        _ => return false,
    };
    let Ok(user) = user else {
        return false;
    };
    let last = ctx.voice_seqs.entry(user).or_insert(ctx.asked_from);
    let newer = seq > *last;
    *last = seq.max(*last);
    ctx.replayed && newer
}

fn write<T: ClientPayload>(live: &Live, id: Option<RequestId>, payload: &T) -> bool {
    let Ok(text) = ClientFrame::new(id, payload).to_json() else {
        return false;
    };
    live.out.try_send(Outbound::Text(text)).is_ok()
}

fn interval(period: Duration) -> Interval {
    let mut i = tokio::time::interval_at(Instant::now() + period, period);
    i.set_missed_tick_behavior(MissedTickBehavior::Delay);
    i
}

async fn fetch_window(
    history: &dyn HistorySource,
    channel: ChannelId,
    newest: Option<owncord_proto::MessageId>,
    recheck: Option<(owncord_proto::MessageId, usize)>,
) -> Result<Fetched, crate::error::ApiError> {
    let latest = history.fetch(channel, HistoryQuery::Latest).await?;
    let oldest_in_page = latest.ids().min();
    let has_more = latest.has_more;
    let mut pages = vec![latest];
    let Some(oldest) = oldest_in_page else {
        return Ok(Fetched {
            pages,
            contiguous: true,
        });
    };
    if let Some((floor, held_pages)) = recheck {
        // Read down through the held rows, so that edits and deletes reach
        // them. Rows the read does not get to are dropped, so it never
        // leaves a hole, and a failed older page keeps what was read. Rows
        // further down than the limit are given up: the newest page alone.
        let (mut before, mut more) = (oldest, has_more);
        let mut left = held_pages + MAX_GAP_PAGES;
        while before > floor && more {
            if left == 0 {
                pages.truncate(1);
                break;
            }
            left -= 1;
            let Ok(page) = history.fetch(channel, HistoryQuery::Before(before)).await else {
                break;
            };
            let Some(min) = page.ids().min() else {
                break;
            };
            (before, more) = (min, page.has_more);
            pages.push(page);
        }
        return Ok(Fetched {
            pages,
            contiguous: true,
        });
    }
    // Fill a gap between what we hold and the newest page, at most
    // MAX_GAP_PAGES pages.
    let Some(mut after) = newest else {
        return Ok(Fetched {
            pages,
            contiguous: true,
        });
    };
    let mut closed = after >= oldest;
    for _ in 0..MAX_GAP_PAGES {
        if closed {
            break;
        }
        let page = history.fetch(channel, HistoryQuery::After(after)).await?;
        let Some(max) = page.ids().max() else {
            closed = true;
            break;
        };
        closed = !page.has_more || max >= oldest;
        pages.push(page);
        after = max;
    }
    if !closed {
        // More is missing than one revalidation reads: show the newest page
        // alone rather than a window with a hole in it.
        pages.truncate(1);
    }
    Ok(Fetched {
        pages,
        contiguous: closed,
    })
}

/// The reader: always reads, so pings are answered and the server never
/// sees a stalled consumer (G-037). Never waits on the reducer: a full
/// queue ends the attempt deliberately.
async fn reader_task(
    mut reader: Box<dyn FrameReader>,
    tx: mpsc::Sender<Inbound>,
    cancel: CancellationToken,
    base: Instant,
    last_rx: Arc<AtomicU64>,
    overflow: Arc<Notify>,
    overflowed: Arc<AtomicBool>,
) {
    let room = Arc::new(Semaphore::new(READER_QUEUE_BYTES));
    loop {
        // Cancel safety: `FrameReader::next` is cancel-safe by contract.
        let ev = tokio::select! {
            biased;
            () = cancel.cancelled() => return,
            ev = reader.next() => ev,
        };
        let ms = u64::try_from(Instant::now().saturating_duration_since(base).as_millis())
            .unwrap_or(u64::MAX);
        last_rx.store(ms, Ordering::Release);
        let (msg, last) = match ev {
            Ok(WsEvent::Text(t)) => {
                let size = u32::try_from(t.len()).unwrap_or(u32::MAX);
                let held = Arc::clone(&room).try_acquire_many_owned(size);
                (held.ok().map(|held| Inbound::Text(t, held)), false)
            }
            Ok(WsEvent::Activity) => (Some(Inbound::Activity), false),
            Ok(WsEvent::Closed { .. }) => (Some(Inbound::Closed), true),
            Err(_) => (Some(Inbound::Failed), true),
        };
        if msg.is_none_or(|msg| tx.try_send(msg).is_err()) {
            overflowed.store(true, Ordering::Release);
            overflow.notify_one();
            return;
        }
        if last {
            return;
        }
    }
}

/// The writer: drains its queue; a frame in flight is never cancelled (the
/// send is not a `select!` arm). Each write has the transport's 10 s
/// deadline.
async fn writer_task(
    mut writer: Box<dyn FrameWriter>,
    mut rx: mpsc::Receiver<Outbound>,
    cancel: CancellationToken,
    failed: Arc<Notify>,
    leaves_unwritten: Arc<AtomicUsize>,
) {
    loop {
        // Cancel safety: only the receive is raced against cancellation.
        let msg = tokio::select! {
            biased;
            msg = rx.recv() => msg,
            () = cancel.cancelled() => return,
        };
        let result = match msg {
            Some(Outbound::Text(t)) => writer.send_text(t).await,
            Some(Outbound::Secret(mut t)) => writer.send_text(std::mem::take(&mut *t)).await,
            Some(Outbound::Leave { text, reply }) => {
                let r = writer.send_text(text).await;
                if r.is_ok() {
                    leaves_unwritten.fetch_sub(1, Ordering::AcqRel);
                    if let Some(reply) = reply {
                        let _ = reply.send(LeaveOutcome::Sent);
                    }
                }
                r
            }
            Some(Outbound::Ping) => writer.ping().await,
            Some(Outbound::Close) => {
                let _ = writer.close().await;
                return;
            }
            None => return,
        };
        if result.is_err() {
            failed.notify_one();
            return;
        }
    }
}

/// Joins every task of `set`; once `kill` fires the rest are aborted first.
async fn join_all(set: &mut JoinSet<()>, kill: &CancellationToken) {
    let mut aborted = false;
    loop {
        // Cancel safety: `cancelled` and `JoinSet::join_next` are
        // cancel-safe.
        tokio::select! {
            biased;
            () = kill.cancelled(), if !aborted => {
                aborted = true;
                set.abort_all();
            }
            next = set.join_next() => {
                if next.is_none() {
                    return;
                }
            }
        }
    }
}

/// Serialises `auth` into one buffer sized up front, so no reallocation
/// leaves a copy of the token behind. The buffer is zeroized when dropped
/// unwritten; the writer moves it into the socket.
fn auth_text(auth: &Auth) -> Option<Zeroizing<String>> {
    let room = AUTH_FRAME_ROOM
        + auth.token.expose_secret().len()
        + auth.identity_public_key.as_ref().map_or(0, String::len);
    let mut buf = Zeroizing::new(Vec::with_capacity(room));
    serde_json::to_writer(&mut *buf, &ClientFrame::new(None, auth)).ok()?;
    match String::from_utf8(std::mem::take(&mut *buf)) {
        Ok(text) => Some(Zeroizing::new(text)),
        Err(e) => {
            // Zeroized on drop.
            let _bytes = Zeroizing::new(e.into_bytes());
            None
        }
    }
}

mod blocks;
mod call_frames;
mod dm_requests;
mod server_frames;
mod warm_save;

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_proto::MAX_WS_MESSAGE_BYTES;

    /// A connection that only ever has large frames.
    struct Flood;

    impl FrameReader for Flood {
        fn next(&mut self) -> crate::connection::BoxFuture<'_, Result<WsEvent, TransportError>> {
            Box::pin(async { Ok(WsEvent::Text("x".repeat(MAX_WS_MESSAGE_BYTES))) })
        }
    }

    #[tokio::test]
    #[expect(
        clippy::disallowed_methods,
        reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
    )]
    async fn unread_frames_end_the_attempt_at_the_byte_budget() {
        let (tx, mut rx) = mpsc::channel(READER_QUEUE);
        let overflowed = Arc::new(AtomicBool::new(false));
        reader_task(
            Box::new(Flood),
            tx,
            CancellationToken::new(),
            Instant::now(),
            Arc::default(),
            Arc::default(),
            Arc::clone(&overflowed),
        )
        .await;
        assert!(overflowed.load(Ordering::Acquire));
        let mut queued = 0;
        while let Ok(Inbound::Text(text, _)) = rx.try_recv() {
            queued += text.len();
        }
        assert_eq!(queued, READER_QUEUE_BYTES);
    }

    #[test]
    fn the_auth_frame_is_serialised_without_reallocating() {
        let token = "t".repeat(3000);
        let auth = Auth {
            token: SecretString::from(token.clone()),
            last_seq: 7,
            epoch: PROTOCOL_EPOCH,
            active_channel_id: None,
            full_state: false,
            wake: false,
            identity_public_key: None,
            features: vec![Auth::FEATURE_VOICE_ROSTER],
        };
        let room = AUTH_FRAME_ROOM + token.len();
        let text = auth_text(&auth).unwrap();
        assert_eq!(text.capacity(), room, "one buffer, never regrown");
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["type"], "auth");
        assert_eq!(v["payload"]["token"], token);
    }
}
