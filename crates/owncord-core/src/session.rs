//! `ServerSession`: one sign-in to one (server, account) (sections 3.4, 4.5).
//!
//! One session task owns the domain state, the outbox, the subscriptions
//! and the connection state machine; it is the reducer. Per connection
//! attempt it starts a reader task and a writer task (split socket), and
//! joins both before the next dial, so attempts never overlap. The task
//! list, queues and ordering guarantees are in
//! `docs/architecture/session.md`.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::Duration;

use owncord_proto::payloads::VoiceWatching;
use owncord_proto::{
    ChannelId, ClientMessageId, MessageId, RequestId, SessionId, UserId, WsErrorCode,
};

use crate::accumulator::DeltaSink;
use crate::asset_api::AssetSource;
use crate::delta::{Rev, WindowKey};
use crate::dm_api::DmSource;
use crate::error::TerminalReason;
use crate::history::HistorySource;
use crate::outbox::Delivery;
use crate::state::DomainState;
use owncord_transport::Unreached;
use secrecy::SecretString;
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

mod actions;
mod age_gate;
mod alerts;
mod blocks;
mod calls;
mod command;
mod connection;
mod dispatch;
mod dm_requests;
mod dms;
mod failure;
mod handle;
mod history;
mod own_status;
mod panes;
mod retry;
mod role_frames;
mod sends;
mod server_frames;
mod server_session;
mod signals;
mod subscriptions;
mod task;
mod told;
mod warm_save;

use connection::{AttemptEnd, Heard, Inbound, Outbound, Phase, Probe, RestartPlan, decode, write};
use dms::DmDone;
use handle::random_bytes;
use history::{FetchResult, PageResult};
use signals::bump;

pub use actions::{
    ACTION_TIMEOUT, ActionOutcome, CallAction, ForwardAction, MAX_PENDING_ACTIONS, MessageAction,
    NewPost, POST_TIMEOUT, PollAction, PollDraft, PollProblem, PostOutcome, PostReply,
    ThreadAction, auto_archive_is_valid, thread_name_is_valid,
};
pub(crate) use actions::{PendingActions, PendingPosts, Waits};
pub use alerts::{AlertMemory, AlertSink, LiveAlert, MAX_UNTRACKED, REPLAY_WINDOW_MS, ReplayGate};
pub use calls::{CallEvent, Calls, RING_SPACING, RING_WINDOW, Rooms, SelfState, VoiceRooms};
pub use command::SessionCommand;
pub use connection::{
    Backoff, Connector, CseqTracker, DropCause, FrameReader, FrameWriter, READER_QUEUE,
    READER_QUEUE_BYTES, SeqState, SeqVerdict, SessionConfig, Socket, SystemClock,
    TransportConnector, WRITER_QUEUE, WallClock, gap_delay, jitter,
};
pub use dms::GroupDmOp;
pub use handle::{CommandRoom, HeldFiles, SendTicket, SessionHandle, new_request_id};
pub use own_status::{
    GameOut, MAX_GAME_NAME_CHARS, MAX_PLAYER_NAME_CHARS, MAX_SONG_CHARS, PRESENCE_GAP,
    PRESENCE_RETRY, PlayedGame, PlayedSong, PresenceChange, PresenceOut, SongOut,
    TYPING_SEND_INTERVAL, TypingOut, Waiting,
};
pub use server_session::{ServerSession, SessionParams};
pub use signals::{
    AttemptId, ConnectionState, LeaveOutcome, OwnVideo, SessionCounters, SessionExit, VoiceFrame,
    VoiceSignal,
};
pub use subscriptions::{SubAction, Subscriptions, VisiblePanes};

/// Capacity of the session command queue (UI -> client commands, 256).
pub const COMMAND_QUEUE: usize = 256;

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

/// How long after its tries a window on screen that could not be brought up
/// to date is read again.
const BEHIND_READ_AFTER: Duration = Duration::from_secs(30);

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
    heard: Arc<Heard>,
    overflow: Arc<Notify>,
    overflowed: Arc<AtomicBool>,
    writer_failed: Arc<Notify>,
    auth_deadline: Instant,
    /// When the socket is given up for a new one, and why.
    gap: Option<(Instant, DropCause)>,
    /// The socket itself said that it is over.
    lost: Option<DropCause>,
    /// The last question whether the server is still there.
    probe: Option<Probe>,
    last_tick: Instant,
    last_tick_wall: u64,
    /// How far the device's clock stepped, in ms, while no answer says yet
    /// that it was not a sleep.
    clock_step: i64,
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
    /// The kinds of message that could not be read: each is logged once.
    unread_kinds: HashSet<owncord_proto::ServerMsgType>,
}

/// How long after its `voice_token` a join waits for who is in the channel.
const ROSTER_WAIT: Duration = Duration::from_secs(10);

/// The shortest and the longest a server's `Retry-After` holds the next
/// dial.
const MIN_BUSY_WAIT: Duration = Duration::from_secs(5);

const MAX_BUSY_WAIT: Duration = Duration::from_secs(60);

/// How long an announced drop may be late before the announcement no longer
/// counts: the restart was given up, or the frame was a replayed old one.
const RESTART_GRACE: Duration = Duration::from_secs(30);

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
    /// Who is in which voice channel, as the signals so far tell it.
    voice_told: BTreeMap<UserId, ChannelId>,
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
    /// A change may have reached the state and not the screen: the next
    /// `ready` tells the screen everything.
    screen_behind: bool,
    told: told::Told,
    /// The last attempt ended with a sign-in that could not be read.
    unreadable: bool,
    /// Why the last dial failed; `None` once one works.
    unreached: Option<Unreached>,
    wake_next_dial: bool,
    /// When the computer last woke up.
    woke_at: Option<Instant>,
    /// The time of day of the last dial, Unix ms.
    dialled_ms: u64,
    leave_owed: bool,
    /// The request of the newest `thread_focus`, and when to send it again
    /// after the server had no budget for it.
    thread_focus_sent: Option<RequestId>,
    thread_focus_at: Option<Instant>,
    /// Focused windows still to be read once more, and when.
    late_reads: Vec<(WindowKey, Instant)>,
    /// The history reads that ended a moment ago: a window, or one of its
    /// messages.
    landed: Vec<(WindowKey, Option<MessageId>, Instant)>,
    /// The emoji or sticker list could not be read.
    lists_missing: bool,
    /// `voice_leave` frames queued to a writer and not yet written.
    leaves_unwritten: Arc<AtomicUsize>,
    restart: Option<RestartPlan>,
    restart_recovery: bool,
    first_auth: Option<(Instant, Instant)>,
    gap_streak: u32,
    last_gap: Option<Instant>,
    /// Wall-clock time (Unix ms) a signed-in socket last brought something;
    /// the voice orchestrator knows about the connection up to then.
    heard_ms: Option<u64>,
    outstanding_join: Option<(RequestId, ChannelId)>,
    /// The last `voice_join` written, until it is refused. Its refusal still
    /// counts after a token of the channel: that one may have answered an
    /// earlier join.
    last_join: Option<RequestId>,
    desk: calls::CallDesk,
    /// The last `voice_camera` and `voice_screenshare` written, newest last,
    /// and whether they turn it on.
    video_frames: Vec<(OwnVideo, RequestId, bool)>,
    /// The video limit and the video repair last signalled.
    video_rules: (u64, bool),
    /// The watch sets last signalled.
    watching: Arc<[VoiceWatching]>,
    /// The next `voice_roster` says all watch sets anew, after a resume. The
    /// ones known stay till then: nobody stopped watching because the
    /// connection was away.
    watching_anew: bool,
    presence: crate::session::PresenceOut,
    /// The game this device shares.
    game: crate::session::GameOut,
    /// The song this device shares.
    song: crate::session::SongOut,
    typing_out: crate::session::TypingOut,
    /// [`SessionCommand::Ping`]s waiting for a `pong`.
    pings: Vec<oneshot::Sender<()>>,
    terminal: Option<TerminalReason>,
    /// [`SessionCommand::CertForgotten`] came since the last dial began.
    cert_forgotten: bool,
    close_reply: Option<oneshot::Sender<()>>,
    history_tx: mpsc::Sender<FetchResult>,
    history_rx: mpsc::Receiver<FetchResult>,
    dms: Arc<dyn DmSource>,
    profile_source: Arc<dyn crate::profile_api::ProfileSource>,
    privacy_source: Arc<dyn crate::privacy_api::PrivacySource>,
    channels_source: Arc<dyn crate::channels_api::ChannelsSource>,
    /// The panes the user sees; the session follows those they agreed to
    /// view ([`Task::agreed_panes`]).
    shown_panes: VisiblePanes,
    /// How often another device withdrew the consent for a channel.
    consents_withdrawn: HashMap<ChannelId, u64>,
    dm_tx: mpsc::Sender<DmDone>,
    dm_rx: mpsc::Receiver<DmDone>,
    assets: Arc<dyn AssetSource>,
    lists_tx: mpsc::Sender<server_frames::ListsRead>,
    lists_rx: mpsc::Receiver<server_frames::ListsRead>,
    /// The warm start: the seed until `run` shows it, then where it saves.
    warm_seed: Option<crate::warm::WarmStart>,
    warm_sink: Option<Arc<dyn crate::warm::WarmSink>>,
    /// The last warm start shown or handed to the sink, and when.
    warm_saved: Option<(crate::warm::WarmStart, Instant)>,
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
    act_tx: mpsc::Sender<actions::ActResult>,
    act_rx: mpsc::Receiver<actions::ActResult>,
    /// Edits, deletes and reactions waiting for their answer.
    actions: PendingActions,
    /// New forum posts without a final answer.
    posts: crate::session::PendingPosts,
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
