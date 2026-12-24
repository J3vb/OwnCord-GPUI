//! `ServerSession`: one sign-in to one (server, account) (sections 3.4, 4.5).
//!
//! One session task owns the domain state, the outbox, the subscriptions
//! and the connection state machine; it is the reducer. Per connection
//! attempt it starts a reader task and a writer task (split socket), and
//! joins both before the next dial, so attempts never overlap. The task
//! list, queues and ordering guarantees are in
//! `docs/architecture-notes/session.md`.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::time::Duration;

use owncord_proto::payloads::{Auth, ClientPayload, MessagePage, ServerPayload, VoiceWatching};
use owncord_proto::{
    ChannelId, ClientFrame, ClientMessageId, Envelope, RequestId, SessionId, UserId, WsErrorCode,
};
use secrecy::SecretString;
use secrecy::zeroize::Zeroizing;
use tokio::sync::{Notify, OwnedSemaphorePermit, mpsc, oneshot, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::accumulator::DeltaSink;
use crate::actions::PendingActions;
use crate::alerts::{AlertMemory, AlertSink, LiveAlert, ReplayGate};
use crate::asset_api::AssetSource;
use crate::connection::{Backoff, Connector, CseqTracker, SeqState, SessionConfig, WallClock};
use crate::delta::{DeltaGroup, DeltaKind, Rev, WindowKey};
use crate::dm_api::DmSource;
use crate::error::TerminalReason;
use crate::history::HistorySource;
use crate::outbox::Delivery;
use crate::state::{DomainState, FetchTicket, PageTicket};
use crate::subscriptions::{Subscriptions, VisiblePanes};
use owncord_transport::Unreached;

mod age_gate;
mod attempt;
mod blocks;
mod call_frames;
mod command;
mod commands;
mod dispatch;
mod dm_requests;
mod failure;
mod forum_posts;
mod forward_actions;
mod handle;
mod history_fetch;
mod msg_actions;
mod poll_actions;
mod server_frames;
mod signals;
mod thread_actions;
mod voice_queue;
mod warm_save;

use attempt::healthy;
pub use command::{GroupDmOp, SessionCommand};
pub use forward_actions::ForwardAction;
use handle::random_bytes;
pub use handle::{
    CommandRoom, HeldFiles, SendTicket, ServerSession, SessionHandle, SessionParams, new_request_id,
};
use signals::bump;
pub use signals::{
    AttemptId, ConnectionState, LeaveOutcome, OwnVideo, SessionCounters, SessionExit, VoiceFrame,
    VoiceSignal,
};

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
    /// A `cseq` gap, an unreadable frame or a certificate the user no longer
    /// trusts: redial now with `last_seq`.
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
    ConsentWritten(Box<age_gate::ConsentWritten>),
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

/// What a history page task delivers.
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
    /// The channel of the last `voice_token` until its `voice_config`: who
    /// is there comes in between, and until this moment is no news.
    roster_due: Option<(ChannelId, Instant)>,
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
    /// The last attempt ended with a sign-in that could not be read.
    unreadable: bool,
    /// Why the last dial failed; `None` once one works.
    unreached: Option<Unreached>,
    wake_next_dial: bool,
    leave_owed: bool,
    /// The request of the newest `thread_focus`, and when to send it again
    /// after the server had no budget for it.
    thread_focus_sent: Option<RequestId>,
    thread_focus_at: Option<Instant>,
    /// Focused windows still to be read once more, and when.
    late_reads: Vec<(WindowKey, Instant)>,
    /// The emoji or sticker list could not be read.
    lists_missing: bool,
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
    /// The last `voice_camera` and `voice_screenshare` written, newest last,
    /// and whether they turn it on.
    video_frames: Vec<(OwnVideo, RequestId, bool)>,
    /// The video limit last signalled.
    video_cap: u64,
    /// The watch sets last signalled.
    watching: Arc<[VoiceWatching]>,
    presence: crate::presence::PresenceOut,
    /// The game this device shares.
    game: crate::game::GameOut,
    typing_out: crate::typing::TypingOut,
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
    /// New forum posts without a final answer.
    posts: crate::forums::PendingPosts,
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
        let status_timer = seed.and_then(|s| s.status_timer);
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
            channels_source: p.channels_source,
            shown_panes: VisiblePanes::default(),
            consents_withdrawn: HashMap::new(),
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
            voice_told: BTreeMap::new(),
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
            unreached: None,
            wake_next_dial: false,
            leave_owed: p.leave_owed,
            thread_focus_sent: None,
            thread_focus_at: None,
            late_reads: Vec::new(),
            lists_missing: false,
            leaves_unwritten: Arc::new(AtomicUsize::new(0)),
            restart: None,
            restart_recovery: false,
            gap_streak: 0,
            last_gap: None,
            outstanding_join: None,
            last_join: None,
            desk: call_frames::CallDesk::default(),
            video_frames: Vec::new(),
            video_cap: 0,
            watching: Arc::default(),
            presence: crate::presence::PresenceOut::new(idle_chosen, status_timer),
            game: crate::game::GameOut::default(),
            typing_out: crate::typing::TypingOut::default(),
            pings: Vec::new(),
            terminal: None,
            cert_forgotten: false,
            close_reply: None,
            history_tx,
            history_rx,
            page_tx,
            page_rx,
            act_tx,
            act_rx,
            actions: PendingActions::default(),
            posts: crate::forums::PendingPosts::default(),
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

    fn set_state(&self, s: ConnectionState) {
        self.state_tx.send_replace(s);
    }
}

fn decode<T: ServerPayload>(env: &Envelope<'_>) -> Result<T, owncord_proto::DecodeError> {
    env.decode::<T>()
}

/// Serialises and queues a frame without waiting. `false` when the writer
/// queue is full or gone.
fn write<T: ClientPayload>(live: &Live, id: Option<RequestId>, payload: &T) -> bool {
    let Ok(text) = ClientFrame::new(id, payload).to_json() else {
        return false;
    };
    live.out.try_send(Outbound::Text(text)).is_ok()
}
