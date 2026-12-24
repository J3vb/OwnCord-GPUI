//! The outbox: sole owner of local echoes (section 4.6).
//!
//! States: `Pending` -> delivered on `chat_send_ok` or the matching
//! `chat_message` (either order, both idempotent); `Pending` -> `Failed` on
//! an `error` or after 15 s. A failed entry stays reconcilable. After every
//! `auth_ok`, an entry whose frame was written but not acknowledged is
//! re-sent with the same `client_message_id`, once per connection and three
//! times at most; an entry never written is sent. They are written in order
//! and paced ([`Outbox::next_due`]), so a full queue stays inside the
//! server's rate limit and slow mode. User Retry reuses the id; an expired id
//! is never re-minted.
//!
//! A message with files is held from the moment it is sent until its uploads
//! are done (D-213): its echo shows, but no frame is written before
//! [`Outbox::release`] gives it the upload ids. The server forgets an unsent
//! upload after a while, so such an entry also expires with its ids.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use owncord_proto::payloads::{Attachment, ChatSend, MessageSticker, message_too_long};
use owncord_proto::{ChannelId, ClientMessageId, MessageId, RequestId, UserId, WsErrorCode};
use tokio::time::Instant;

use owncord_text::RichText;

use crate::rows::{Byline, FailReason, MessageKey, MessageRow, ReplyRef, RowState, rich_of};

/// Most entries per (server, account).
pub const MAX_OUTBOX_ENTRIES: usize = 64;
/// Most text bytes across all entries.
pub const MAX_OUTBOX_BYTES: usize = 128 * 1024;
/// A written entry with no acknowledgement fails after this long.
pub const ACK_TIMEOUT: Duration = Duration::from_secs(15);
/// At most [`SEND_BURST`] messages are written per this long. The server
/// takes 10 a second; half of that stays under it when the network bunches
/// two windows together.
pub const SEND_WINDOW: Duration = Duration::from_secs(1);
/// See [`SEND_WINDOW`].
pub const SEND_BURST: usize = 5;
/// Transport re-sends of an unacknowledged entry, one per `auth_ok`. Bounded,
/// so a frame that ends the connection cannot do so for ever.
const MAX_RESENDS: u8 = 3;
/// Added to a channel's slow-mode time: the server counts from when it took
/// the last message, a little after it was written here.
const SLOW_MODE_MARGIN: Duration = Duration::from_millis(500);
/// The longest slow mode a queued message waits out. Under a longer one it
/// is written at once and the server answers: a message that goes out
/// minutes later on its own would surprise its author.
pub const MAX_SLOW_MODE_WAIT: Duration = Duration::from_secs(60);
/// The longest retry window the protocol allows (24 h).
pub const MAX_RETRY_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);
/// Acknowledged ids remembered so a late duplicate ack is a no-op.
const ACKED_MEMORY: usize = 256;

/// Why a send was refused before it reached the outbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OutboxError {
    /// No text.
    #[error("the message is empty")]
    Empty,
    /// More than 4,000 characters.
    #[error("the message is too long")]
    TooLong,
    /// 64 messages or 128 KiB are already waiting.
    #[error("too many unsent messages")]
    Full,
    /// No entry with this id.
    #[error("no such unsent message")]
    Unknown,
    /// The entry's id is older than the retry window: copy or discard it.
    #[error("the message is too old to retry")]
    Expired,
    /// The entry is still waiting for its acknowledgement.
    #[error("the message is still being sent")]
    InFlight,
    /// The entry still needs its files: its uploads are what to retry.
    #[error("the message's files are not uploaded")]
    NotUploaded,
}

/// What became of a message with files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    /// The server stored it, or refused it only for its files. These upload
    /// ids were not attached (none, as a rule).
    Answered {
        /// The ids left out.
        skipped: Vec<String>,
    },
    /// The user discarded it.
    Discarded,
    /// Not the end: its uploads grew old before it was ever sent, so it is
    /// held again until [`Outbox::release`] names new ones.
    Lapsed,
}

/// The message a send replies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplyTo {
    /// The replied-to message.
    pub id: MessageId,
    /// Ping its author.
    pub ping: bool,
}

/// An entry as it is kept across a restart (section 4.6).
#[derive(Clone, PartialEq, Eq)]
pub struct StoredSend {
    /// Its id, never minted again.
    pub id: ClientMessageId,
    /// The channel, DM or thread.
    pub channel: ChannelId,
    /// The text.
    pub content: Arc<str>,
    /// The message it replies to.
    pub reply: Option<ReplyTo>,
}

impl std::fmt::Debug for StoredSend {
    /// Ids and sizes only, never the text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredSend")
            .field("id", &self.id)
            .field("channel", &self.channel)
            .field("content_len", &self.content.len())
            .finish_non_exhaustive()
    }
}

/// Keeps the outbox's entries for the next run.
pub trait UnsentSink: Send + Sync + 'static {
    /// The entries now, oldest first. Called after every entry that comes
    /// or goes; must not block.
    fn save(&self, sends: Vec<StoredSend>);
}

/// A session's kept entries: what the last run left and where changes go.
#[derive(Clone)]
pub struct Unsent {
    /// Left by the last run, oldest first.
    pub seed: Vec<StoredSend>,
    /// Where the outbox reports its entries.
    pub sink: Arc<dyn UnsentSink>,
}

impl std::fmt::Debug for Unsent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Unsent")
            .field("seed", &self.seed.len())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryState {
    Pending,
    Failed(FailReason),
}

#[derive(Clone)]
struct Entry {
    id: ClientMessageId,
    channel: ChannelId,
    content: Arc<str>,
    /// `content` parsed once for every echo built from it.
    rich: Arc<RichText>,
    reply: Option<ReplyTo>,
    /// Its files: placeholders while `held`, then the uploads.
    files: Arc<[Attachment]>,
    /// The sticker of a sticker message; `content` is then what the server
    /// will call it, and is not sent.
    sticker: Option<MessageSticker>,
    /// When the server may forget the uploads (server-corrected Unix ms).
    files_until: Option<u64>,
    /// Waits for its uploads: nothing is written.
    held: bool,
    state: EntryState,
    /// Envelope id of the latest frame written for it.
    request: Option<RequestId>,
    /// When the latest frame was handed to the writer.
    written_at: Option<Instant>,
    /// Transport re-sends written after an `auth_ok`.
    resends: u8,
    /// A frame of it was handed to a connection: the server may have it.
    sent: bool,
    /// To be written once its turn comes; its acknowledgement time has not
    /// started.
    owed: bool,
    /// It was queued while offline, so it waits out slow mode. A message
    /// sent while connected does not: the server's refusal is its answer.
    queued: bool,
    /// The envelope id the sender asked for.
    asked: Option<RequestId>,
}

impl Entry {
    fn files_gone(&self, now_ms: u64) -> bool {
        self.files_until.is_some_and(|t| now_ms >= t)
    }
}

impl std::fmt::Debug for Entry {
    /// Ids and sizes only, never the text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Entry")
            .field("id", &self.id)
            .field("channel", &self.channel)
            .field("content_len", &self.content.len())
            .field("reply", &self.reply)
            .field("files", &self.files.len())
            .field("held", &self.held)
            .field("state", &self.state)
            .field("resends", &self.resends)
            .finish_non_exhaustive()
    }
}

/// What an acknowledgement did.
#[derive(Clone, PartialEq, Eq)]
pub enum Ack {
    /// The entry became a server row; the caller reconciles the echo.
    Reconciled {
        /// The echo's id.
        local: ClientMessageId,
        /// Its channel.
        channel: ChannelId,
        /// Its text (to build the row when only `chat_send_ok` came).
        content: Arc<str>,
        /// The text parsed.
        rich: Arc<RichText>,
        /// The message it replies to, if any.
        reply: Option<MessageId>,
        /// The files it named.
        files: Arc<[Attachment]>,
        /// The sticker it is.
        sticker: Option<MessageSticker>,
    },
    /// Already acknowledged (a duplicate ack); nothing to do.
    AlreadyAcked,
    /// Not an entry of this outbox.
    Unknown,
}

impl std::fmt::Debug for Ack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Reconciled { local, channel, .. } => f
                .debug_struct("Reconciled")
                .field("local", local)
                .field("channel", channel)
                .finish_non_exhaustive(),
            Self::AlreadyAcked => f.write_str("AlreadyAcked"),
            Self::Unknown => f.write_str("Unknown"),
        }
    }
}

/// The outbox of one (server, account).
#[derive(Default)]
pub struct Outbox {
    entries: VecDeque<Entry>,
    acked: VecDeque<(ClientMessageId, MessageId)>,
    /// Where the last entry the server accepted went.
    accepted: Option<ChannelId>,
    /// When the last [`SEND_BURST`] messages were written, oldest first.
    written: VecDeque<Instant>,
    /// When the last message was written to each channel.
    last_in: BTreeMap<ChannelId, Instant>,
    /// Told of every entry that comes or goes.
    kept: Option<Arc<dyn UnsentSink>>,
}

impl std::fmt::Debug for Outbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Outbox")
            .field("entries", &self.entries)
            .field("kept", &self.kept.is_some())
            .finish_non_exhaustive()
    }
}

impl Outbox {
    /// An empty outbox.
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes over what the last run left, as failed entries the user may
    /// retry, and reports every later change to the sink. Entries past the
    /// limits, empty, too long or already here are left out.
    pub fn restore(&mut self, unsent: Unsent) {
        for s in unsent.seed {
            let known = self.entries.iter().any(|e| e.id == s.id);
            let empty = s.content.trim().is_empty();
            if known || empty || self.admit(&s.content).is_err() {
                continue;
            }
            self.entries.push_back(Entry {
                id: s.id,
                channel: s.channel,
                rich: rich_of(&s.content),
                content: s.content,
                reply: s.reply,
                files: Arc::default(),
                sticker: None,
                files_until: None,
                held: false,
                state: EntryState::Failed(FailReason::Recovered),
                request: None,
                written_at: None,
                resends: 0,
                // The last run may have written it: its id stays.
                sent: true,
                owed: false,
                queued: false,
                asked: None,
            });
        }
        self.kept = Some(unsent.sink);
    }

    /// A message with files is left out: the next run has no files to send
    /// with it, and Retry would send it without them. So is a sticker, which
    /// is one click to send again.
    fn keep(&self) {
        let Some(sink) = &self.kept else {
            return;
        };
        sink.save(
            self.entries
                .iter()
                .filter(|e| e.files.is_empty() && e.sticker.is_none())
                .map(|e| StoredSend {
                    id: e.id,
                    channel: e.channel,
                    content: Arc::clone(&e.content),
                    reply: e.reply,
                })
                .collect(),
        );
    }

    /// Whether there is room for `content` among the entries.
    fn admit(&self, content: &str) -> Result<(), OutboxError> {
        if message_too_long(content) {
            return Err(OutboxError::TooLong);
        }
        if self.entries.len() >= MAX_OUTBOX_ENTRIES
            || self.bytes().saturating_add(content.len()) > MAX_OUTBOX_BYTES
        {
            return Err(OutboxError::Full);
        }
        Ok(())
    }

    /// Entries waiting or failed.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing waits.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn bytes(&self) -> usize {
        self.entries.iter().map(|e| e.content.len()).sum()
    }

    /// Adds a message with an id minted once from `millis` (already
    /// `max(server-corrected now, retry floor)`) and `random`.
    ///
    /// # Errors
    ///
    /// [`OutboxError::Empty`], [`OutboxError::TooLong`] or
    /// [`OutboxError::Full`].
    pub fn enqueue(
        &mut self,
        channel: ChannelId,
        content: &str,
        millis: u64,
        random: [u8; 16],
    ) -> Result<ClientMessageId, OutboxError> {
        self.enqueue_reply(channel, content, None, millis, random)
    }

    /// [`Outbox::enqueue`] for a message that may reply to another.
    ///
    /// # Errors
    ///
    /// As [`Outbox::enqueue`].
    pub fn enqueue_reply(
        &mut self,
        channel: ChannelId,
        content: &str,
        reply: Option<ReplyTo>,
        millis: u64,
        random: [u8; 16],
    ) -> Result<ClientMessageId, OutboxError> {
        if content.trim().is_empty() {
            return Err(OutboxError::Empty);
        }
        self.push(
            channel,
            content,
            reply,
            Arc::default(),
            None,
            millis,
            random,
        )
    }

    /// Adds a sticker message. Its row reads as the server's will.
    ///
    /// # Errors
    ///
    /// As [`Outbox::enqueue`]; [`OutboxError::Empty`] for a deleted sticker.
    pub fn enqueue_sticker(
        &mut self,
        channel: ChannelId,
        sticker: MessageSticker,
        reply: Option<ReplyTo>,
        millis: u64,
        random: [u8; 16],
    ) -> Result<ClientMessageId, OutboxError> {
        if sticker.id.is_none() {
            return Err(OutboxError::Empty);
        }
        let content = format!("[Sticker: {}]", sticker.name);
        let files = Arc::default();
        self.push(
            channel,
            &content,
            reply,
            files,
            Some(sticker),
            millis,
            random,
        )
    }

    /// Adds a message with files, held until [`Outbox::release`]. Its text
    /// may be empty; `files` are what the echo shows meanwhile.
    ///
    /// # Errors
    ///
    /// As [`Outbox::enqueue`]; [`OutboxError::Empty`] for no files.
    pub fn enqueue_held(
        &mut self,
        channel: ChannelId,
        content: &str,
        reply: Option<ReplyTo>,
        files: Arc<[Attachment]>,
        millis: u64,
        random: [u8; 16],
    ) -> Result<ClientMessageId, OutboxError> {
        if files.is_empty() {
            return Err(OutboxError::Empty);
        }
        self.push(channel, content, reply, files, None, millis, random)
    }

    #[expect(clippy::too_many_arguments, reason = "the fields of one entry")]
    fn push(
        &mut self,
        channel: ChannelId,
        content: &str,
        reply: Option<ReplyTo>,
        files: Arc<[Attachment]>,
        sticker: Option<MessageSticker>,
        millis: u64,
        random: [u8; 16],
    ) -> Result<ClientMessageId, OutboxError> {
        self.admit(content)?;
        let id = ClientMessageId::new(millis, random).ok_or(OutboxError::Expired)?;
        self.entries.push_back(Entry {
            id,
            channel,
            content: Arc::from(content),
            rich: rich_of(content),
            reply,
            held: !files.is_empty(),
            files,
            sticker,
            files_until: None,
            state: EntryState::Pending,
            request: None,
            written_at: None,
            resends: 0,
            sent: false,
            owed: false,
            queued: false,
            asked: None,
        });
        self.keep();
        Ok(id)
    }

    /// The uploads of a held entry are done: it may be written now, naming
    /// `files`, until `until` (server-corrected Unix ms). `false` for an
    /// entry that does not wait for them (any more).
    pub fn release(&mut self, id: ClientMessageId, files: Arc<[Attachment]>, until: u64) -> bool {
        let waits = |e: &&mut Entry| e.id == id && e.held && e.state == EntryState::Pending;
        let Some(e) = self.entries.iter_mut().find(waits) else {
            return false;
        };
        e.held = false;
        e.files = files;
        e.files_until = Some(until);
        true
    }

    /// Shows a held entry as failed, or (`None`) as waiting again. `false`
    /// for an entry that is not held or whose id expired.
    pub fn set_held(&mut self, id: ClientMessageId, failed: Option<FailReason>) -> bool {
        let Some(e) = self.entries.iter_mut().find(|e| e.id == id && e.held) else {
            return false;
        };
        if e.state == EntryState::Failed(FailReason::Expired) {
            return false;
        }
        e.state = failed.map_or(EntryState::Pending, EntryState::Failed);
        true
    }

    /// The frame of `id` was handed to a connection.
    pub fn note_sent(&mut self, id: ClientMessageId) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.sent = true;
        }
    }

    /// Holds again every released entry that was never sent and whose
    /// uploads the server may have forgotten at `now_ms` (server-corrected
    /// Unix ms). Returns their ids.
    pub fn hold_lapsed(&mut self, now_ms: u64) -> Vec<ClientMessageId> {
        let mut out = Vec::new();
        for e in &mut self.entries {
            let waiting = matches!(
                e.state,
                EntryState::Pending | EntryState::Failed(FailReason::Timeout)
            );
            if e.held || e.sent || !waiting || !e.files_gone(now_ms) {
                continue;
            }
            e.held = true;
            e.files_until = None;
            e.state = EntryState::Pending;
            e.request = None;
            e.written_at = None;
            e.resends = 0;
            e.owed = false;
            out.push(e.id);
        }
        out
    }

    /// The upload ids `id` names.
    pub fn file_ids(&self, id: ClientMessageId) -> Vec<String> {
        let e = self.entries.iter().find(|e| e.id == id);
        e.map(|e| e.files.iter().map(|f| f.id.clone()).collect())
            .unwrap_or_default()
    }

    /// Whether a send to `channel` is on the wire and not yet answered.
    pub fn awaiting(&self, channel: ChannelId) -> bool {
        self.entries.iter().any(|e| {
            e.channel == channel && e.state == EntryState::Pending && e.written_at.is_some()
        })
    }

    /// Whether `id` is still an entry.
    pub fn contains(&self, id: ClientMessageId) -> bool {
        self.entries.iter().any(|e| e.id == id)
    }

    /// The `chat_send` for `id`, recorded as written with `request` at
    /// `now`. `None` for an unknown id or a held entry.
    pub fn frame_for(
        &mut self,
        id: ClientMessageId,
        request: RequestId,
        now: Instant,
    ) -> Option<ChatSend> {
        let e = self.entries.iter_mut().find(|e| e.id == id && !e.held)?;
        e.resends = e.resends.saturating_add(u8::from(e.written_at.is_some()));
        e.request = Some(request);
        e.written_at = Some(now);
        e.state = EntryState::Pending;
        e.owed = false;
        if self.written.len() >= SEND_BURST {
            self.written.pop_front();
        }
        self.written.push_back(now);
        self.last_in
            .retain(|_, t| now.saturating_duration_since(*t) <= MAX_SLOW_MODE_WAIT * 2);
        self.last_in.insert(e.channel, now);
        Some(ChatSend {
            channel_id: e.channel,
            content: match e.sticker {
                Some(_) => String::new(),
                None => e.content.to_string(),
            },
            reply_to: e.reply.map(|r| r.id),
            reply_ping: e.reply.is_some_and(|r| r.ping),
            attachments: e.files.iter().map(|f| f.id.clone()).collect(),
            client_message_id: Some(e.id),
            sticker_id: e.sticker.as_ref().and_then(|s| s.id),
        })
    }

    /// After an `auth_ok`, owes the server the entries never written and
    /// those written but not acknowledged that have re-sends left. Entries that failed by refusal or expiry wait for the user,
    /// held ones for their uploads. An entry whose uploads the server may
    /// have forgotten by `now_ms` is left to [`Outbox::hold_lapsed`] or
    /// [`Outbox::expire`]: sent now, it could arrive without them.
    /// Returns the entries whose shown state changed.
    pub fn after_auth_ok(&mut self, now_ms: u64) -> Vec<ClientMessageId> {
        let mut changed = Vec::new();
        for e in &mut self.entries {
            let retryable = matches!(
                e.state,
                EntryState::Pending | EntryState::Failed(FailReason::Timeout)
            );
            if !retryable || e.held || e.files_gone(now_ms) {
                e.owed = false;
                continue;
            }
            if !e.owed && e.written_at.is_some() && e.resends >= MAX_RESENDS {
                continue;
            }
            e.owed = true;
            // A re-send needs no wait: the server answers one it took from
            // its receipt, and one it never got cost no slow mode.
            e.queued = e.written_at.is_none();
            if e.state != EntryState::Pending {
                e.state = EntryState::Pending;
                changed.push(e.id);
            }
        }
        changed
    }

    /// Owes the server the entry `id` the user sends or retries while
    /// connected, with `request` as its envelope id. A held entry is owed
    /// once its uploads are done.
    pub fn owe(&mut self, id: ClientMessageId, request: Option<RequestId>) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id && !e.held) {
            e.owed = true;
            // Its uploads may end after a later message went out, so one
            // with files waits for the channel's slow mode.
            e.queued = !e.files.is_empty();
            e.asked = request;
        }
    }

    /// The envelope id asked for with [`Outbox::owe`].
    pub fn take_request(&mut self, id: ClientMessageId) -> Option<RequestId> {
        self.entries.iter_mut().find(|e| e.id == id)?.asked.take()
    }

    /// The owed entry to write next and when its turn is (at or before
    /// `now`: at once). A channel's entries keep their order; a channel that
    /// waits for its slow mode (`slow_mode`, zero for none) holds up no
    /// other.
    pub fn next_due(
        &self,
        now: Instant,
        slow_mode: impl Fn(ChannelId) -> Duration,
    ) -> Option<(Instant, ClientMessageId)> {
        let mut seen = BTreeSet::new();
        let (at, id) = self
            .entries
            .iter()
            .filter(|e| e.owed && !e.held && seen.insert(e.channel))
            .map(|e| {
                let gap = Some(slow_mode(e.channel))
                    .filter(|g| e.queued && !g.is_zero() && *g <= MAX_SLOW_MODE_WAIT);
                let at = self
                    .last_in
                    .get(&e.channel)
                    .zip(gap)
                    .map_or(now, |(last, gap)| (*last + gap + SLOW_MODE_MARGIN).max(now));
                (at, e.id)
            })
            // The first of the earliest: the order they were sent in.
            .min_by_key(|(at, _)| *at)?;
        let burst = self
            .written
            .front()
            .filter(|_| self.written.len() >= SEND_BURST)
            .map_or(at, |first| *first + SEND_WINDOW);
        Some((at.max(burst), id))
    }

    /// Entries never written yet (sent at once while connected).
    pub fn unwritten(&self) -> Vec<ClientMessageId> {
        self.entries
            .iter()
            .filter(|e| e.state == EntryState::Pending && e.written_at.is_none() && !e.held)
            .map(|e| e.id)
            .collect()
    }

    fn reconcile(&mut self, idx: usize, message: MessageId) -> Ack {
        let Some(e) = self.entries.remove(idx) else {
            return Ack::Unknown;
        };
        if self.acked.len() >= ACKED_MEMORY {
            self.acked.pop_front();
        }
        self.acked.push_back((e.id, message));
        self.keep();
        self.accepted = Some(e.channel);
        Ack::Reconciled {
            local: e.id,
            channel: e.channel,
            content: e.content,
            rich: e.rich,
            reply: e.reply.map(|r| r.id),
            files: e.files,
            sticker: e.sticker,
        }
    }

    /// The channel of an entry accepted since the last call.
    pub fn take_accepted(&mut self) -> Option<ChannelId> {
        self.accepted.take()
    }

    /// A `chat_send_ok` (matched by `client_message_id`, else by envelope
    /// id) or a `chat_message` echoing `client_message_id`. Idempotent.
    pub fn acknowledge(
        &mut self,
        id: Option<ClientMessageId>,
        request: Option<RequestId>,
        message: MessageId,
    ) -> Ack {
        if let Some(cmid) = id {
            if self.acked.iter().any(|(c, _)| *c == cmid) {
                return Ack::AlreadyAcked;
            }
            if let Some(idx) = self.entries.iter().position(|e| e.id == cmid) {
                return self.reconcile(idx, message);
            }
        }
        if let Some(req) = request
            && let Some(idx) = self.entries.iter().position(|e| e.request == Some(req))
        {
            return self.reconcile(idx, message);
        }
        if self.acked.iter().any(|(_, m)| *m == message) {
            return Ack::AlreadyAcked;
        }
        Ack::Unknown
    }

    /// An `error` answering `request`: the entry fails with `code`. Returns
    /// its id.
    pub fn refuse(
        &mut self,
        request: RequestId,
        code: Option<WsErrorCode>,
    ) -> Option<ClientMessageId> {
        let e = self
            .entries
            .iter_mut()
            .find(|e| e.request == Some(request))?;
        e.state = EntryState::Failed(FailReason::Refused(code));
        e.owed = false;
        Some(e.id)
    }

    /// Fails written entries older than [`ACK_TIMEOUT`], and entries whose
    /// id is older than `retry_window` at `now_ms` (Unix ms, server
    /// corrected), or that were sent and whose uploads the server may have
    /// forgotten by then. Returns every entry whose state changed.
    pub fn expire(
        &mut self,
        now: Instant,
        now_ms: u64,
        retry_window: Duration,
    ) -> Vec<ClientMessageId> {
        let window_ms =
            u64::try_from(retry_window.min(MAX_RETRY_WINDOW).as_millis()).unwrap_or(u64::MAX);
        let mut changed = Vec::new();
        for e in &mut self.entries {
            let expired = now_ms.saturating_sub(e.id.millis()) > window_ms
                || (e.sent && e.files_gone(now_ms));
            if expired && e.state != EntryState::Failed(FailReason::Expired) {
                e.state = EntryState::Failed(FailReason::Expired);
                e.owed = false;
                changed.push(e.id);
                continue;
            }
            if e.state == EntryState::Pending
                && !e.owed
                && e.written_at
                    .is_some_and(|t| now.saturating_duration_since(t) >= ACK_TIMEOUT)
            {
                e.state = EntryState::Failed(FailReason::Timeout);
                changed.push(e.id);
            }
        }
        changed
    }

    /// User Retry with the same id. A reply the server refused as a bad
    /// request goes out as a plain message.
    ///
    /// # Errors
    ///
    /// [`OutboxError::Unknown`], [`OutboxError::InFlight`],
    /// [`OutboxError::NotUploaded`] or [`OutboxError::Expired`] (the text
    /// stays for copying).
    pub fn retry(&mut self, id: ClientMessageId) -> Result<(), OutboxError> {
        let e = self
            .entries
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or(OutboxError::Unknown)?;
        match e.state {
            EntryState::Pending => Err(OutboxError::InFlight),
            EntryState::Failed(FailReason::Expired) => Err(OutboxError::Expired),
            EntryState::Failed(_) if e.held => Err(OutboxError::NotUploaded),
            EntryState::Failed(reason) => {
                // What a reply is refused for is its original, deleted
                // meanwhile: the same reply would be refused each time.
                let plain = reason == FailReason::Refused(Some(WsErrorCode::BadRequest))
                    && e.reply.take().is_some();
                e.state = EntryState::Pending;
                e.written_at = None;
                e.request = None;
                e.resends = 0;
                if plain {
                    self.keep();
                }
                Ok(())
            }
        }
    }

    /// Gives every waiting text no connection has had an id minted from
    /// `millis`, once the server's clock is known. Returns each old id, the
    /// new one and the channel.
    pub fn remint(&mut self, millis: u64, random: impl Fn() -> [u8; 16]) -> Vec<Reminted> {
        self.remint_where(millis, random, |e| {
            !e.sent && e.state == EntryState::Pending
        })
    }

    /// The same for every text the server refused with an id from later than
    /// `millis`, which it does not take: a retry would be refused again. It
    /// kept nothing under the old id.
    pub fn remint_refused(&mut self, millis: u64, random: impl Fn() -> [u8; 16]) -> Vec<Reminted> {
        let refused = EntryState::Failed(FailReason::Refused(Some(WsErrorCode::BadRequest)));
        self.remint_where(millis, random, |e| {
            e.state == refused && e.id.millis() > millis
        })
    }

    fn remint_where(
        &mut self,
        millis: u64,
        random: impl Fn() -> [u8; 16],
        pick: impl Fn(&Entry) -> bool,
    ) -> Vec<Reminted> {
        let mut out = Vec::new();
        for e in &mut self.entries {
            if e.held || !e.files.is_empty() || !pick(e) {
                continue;
            }
            if let Some(id) = ClientMessageId::new(millis, random()) {
                out.push((e.id, id, e.channel));
                e.id = id;
            }
        }
        if !out.is_empty() {
            self.keep();
        }
        out
    }

    /// Whether there is no room for `content`.
    pub fn is_full(&self, content: &str) -> bool {
        matches!(self.admit(content), Err(OutboxError::Full))
    }

    /// The entries `pick` picks by channel and whether they failed.
    pub fn ids_where(&self, pick: impl Fn(ChannelId, bool) -> bool) -> Vec<ClientMessageId> {
        self.entries
            .iter()
            .filter(|e| pick(e.channel, matches!(e.state, EntryState::Failed(_))))
            .map(|e| e.id)
            .collect()
    }

    /// Discards an entry (the user chose discard).
    pub fn discard(&mut self, id: ClientMessageId) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        let gone = before != self.entries.len();
        if gone {
            self.keep();
        }
        gone
    }

    /// The echo row of `id` for author `me`.
    pub fn echo_row(
        &self,
        id: ClientMessageId,
        me: UserId,
        my_name: &Arc<str>,
    ) -> Option<MessageRow> {
        let e = self.entries.iter().find(|e| e.id == id)?;
        Some(echo(e, me, my_name))
    }

    /// Every echo row of `channel`, oldest first (a snapshot includes them).
    pub fn echoes_for(
        &self,
        channel: ChannelId,
        me: UserId,
        my_name: &Arc<str>,
    ) -> Vec<MessageRow> {
        self.entries
            .iter()
            .filter(|e| e.channel == channel)
            .map(|e| echo(e, me, my_name))
            .collect()
    }
}

/// An entry's old id, its new one and its channel.
pub type Reminted = (ClientMessageId, ClientMessageId, ChannelId);

/// The files as an echo shows them: cards by name, as in the current client,
/// until the server's row brings the pictures.
fn cards(files: &Arc<[Attachment]>) -> Arc<[Attachment]> {
    files
        .iter()
        .map(|f| Attachment {
            mime_type: Some("application/octet-stream".into()),
            width: None,
            height: None,
            ..f.clone()
        })
        .collect()
}

/// When the message was sent, from its id (the server's clock), as the server
/// writes its times.
fn sent_at(id: ClientMessageId) -> Arc<str> {
    let ms = i64::try_from(id.millis()).ok();
    ms.and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map_or_else(|| Arc::from(""), |t| Arc::from(t.to_string()))
}

fn echo(e: &Entry, me: UserId, my_name: &Arc<str>) -> MessageRow {
    MessageRow {
        key: MessageKey::Local(e.id),
        channel: e.channel,
        author: me,
        author_name: Arc::clone(my_name),
        byline: Byline::Member,
        author_avatar: None,
        kind: None,
        content: Arc::clone(&e.content),
        rich: Arc::clone(&e.rich),
        timestamp: sent_at(e.id),
        edited_at: None,
        attachments: cards(&e.files),
        link_cards: Default::default(),
        client_message_id: Some(e.id),
        mentions: Default::default(),
        reply: e.reply.map(|r| {
            Arc::new(ReplyRef {
                id: r.id,
                snippet: None,
            })
        }),
        reactions: Arc::default(),
        pinned: false,
        thread: None,
        group_event: None,
        call: None,
        sticker: e.sticker.clone(),
        poll: None,
        forward: None,
        state: match e.state {
            EntryState::Pending => RowState::Pending,
            EntryState::Failed(r) => RowState::Failed(r),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_proto::payloads::MAX_MESSAGE_CHARS;

    const NOW_MS: u64 = 1_800_000_000_000;

    fn ch() -> ChannelId {
        ChannelId::new(5).unwrap()
    }

    fn req(n: u8) -> RequestId {
        RequestId::from_random_bytes([n; 16])
    }

    #[test]
    fn ack_then_message_and_message_then_ack_are_idempotent() {
        let t = Instant::now();
        let mut o = Outbox::new();
        let a = o.enqueue(ch(), "hi", NOW_MS, [1; 16]).unwrap();
        o.frame_for(a, req(1), t).unwrap();
        let m = MessageId::new(10).unwrap();
        assert!(matches!(
            o.acknowledge(Some(a), Some(req(1)), m),
            Ack::Reconciled { .. }
        ));
        assert_eq!(o.acknowledge(Some(a), None, m), Ack::AlreadyAcked);
        assert_eq!(o.acknowledge(None, Some(req(1)), m), Ack::AlreadyAcked);
        assert!(o.is_empty());

        let b = o.enqueue(ch(), "yo", NOW_MS, [2; 16]).unwrap();
        o.frame_for(b, req(2), t).unwrap();
        let m2 = MessageId::new(11).unwrap();
        assert!(matches!(
            o.acknowledge(Some(b), None, m2),
            Ack::Reconciled { .. }
        ));
        assert_eq!(o.acknowledge(Some(b), Some(req(2)), m2), Ack::AlreadyAcked);
    }

    #[test]
    fn a_sticker_goes_out_by_its_id_and_is_not_kept_for_the_next_run() {
        struct Kept(std::sync::Mutex<Vec<StoredSend>>);
        impl UnsentSink for Kept {
            fn save(&self, sends: Vec<StoredSend>) {
                *self.0.lock().unwrap() = sends;
            }
        }
        let sink = Arc::new(Kept(std::sync::Mutex::default()));
        let mut o = Outbox::new();
        o.restore(Unsent {
            seed: Vec::new(),
            sink: Arc::clone(&sink) as _,
        });
        let wave = MessageSticker {
            id: Some(3),
            name: "Wave".into(),
        };
        let id = o
            .enqueue_sticker(ch(), wave.clone(), None, NOW_MS, [1; 16])
            .unwrap();
        o.enqueue(ch(), "hi", NOW_MS, [2; 16]).unwrap();
        assert_eq!(sink.0.lock().unwrap().len(), 1, "only the text is kept");

        let me = UserId::new(1).unwrap();
        let row = o.echo_row(id, me, &"alice".into()).unwrap();
        assert_eq!(row.sticker.as_ref(), Some(&wave));
        assert_eq!(&*row.content, "[Sticker: Wave]");

        let frame = o.frame_for(id, req(1), Instant::now()).unwrap();
        assert_eq!(frame.sticker_id, Some(3));
        assert!(frame.content.is_empty());
        assert_eq!(frame.client_message_id, Some(id));

        let gone = MessageSticker { id: None, ..wave };
        assert_eq!(
            o.enqueue_sticker(ch(), gone, None, NOW_MS, [3; 16]),
            Err(OutboxError::Empty)
        );
    }

    #[test]
    fn written_entries_are_resent_once_a_connection_with_the_same_id() {
        let t = Instant::now();
        let mut o = Outbox::new();
        let a = o.enqueue(ch(), "hi", NOW_MS, [1; 16]).unwrap();
        let b = o.enqueue(ch(), "never written", NOW_MS, [2; 16]).unwrap();
        let first = o.frame_for(a, req(1), t).unwrap();
        assert!(
            o.after_auth_ok(NOW_MS).is_empty(),
            "both still show as sending"
        );
        assert_eq!(due(&o, t), Some((t, a)));
        let again = o.frame_for(a, req(3), t).unwrap();
        assert_eq!(first.client_message_id, again.client_message_id);
        // Cut before `b` was written: it is still owed.
        assert_eq!(due(&o, t), Some((t, b)));
        o.frame_for(b, req(4), t).unwrap();
        assert_eq!(due(&o, t), None);
        for n in 1..MAX_RESENDS {
            o.after_auth_ok(NOW_MS);
            assert_eq!(due(&o, t).map(|d| d.1), Some(a), "drop {n}");
            o.frame_for(a, req(5), t).unwrap();
            o.frame_for(b, req(6), t).unwrap();
        }
        // `a` has used its re-sends; `b` has one left.
        o.after_auth_ok(NOW_MS);
        assert_eq!(due(&o, t).map(|d| d.1), Some(b));
        o.frame_for(b, req(7), t).unwrap();
        o.after_auth_ok(NOW_MS);
        assert_eq!(due(&o, t), None);
    }

    fn due(o: &Outbox, now: Instant) -> Option<(Instant, ClientMessageId)> {
        o.next_due(now, |_| Duration::ZERO)
    }

    /// Writes everything whose turn comes, and returns when each went out.
    fn drain(
        o: &mut Outbox,
        from: Instant,
        slow: impl Fn(ChannelId) -> Duration,
    ) -> Vec<(Duration, ClientMessageId)> {
        let mut now = from;
        let mut out = Vec::new();
        while let Some((at, id)) = o.next_due(now, &slow) {
            now = at;
            o.frame_for(id, req(9), now).unwrap();
            out.push((now - from, id));
        }
        out
    }

    #[test]
    fn a_full_queue_stays_inside_the_rate_limit_and_in_order() {
        let t = Instant::now();
        let mut o = Outbox::new();
        let ids: Vec<_> = (0..MAX_OUTBOX_ENTRIES)
            .map(|i| {
                let b = u8::try_from(i).unwrap();
                o.enqueue(ch(), "m", NOW_MS, [b; 16]).unwrap()
            })
            .collect();
        o.after_auth_ok(NOW_MS);
        let sent = drain(&mut o, t, |_| Duration::ZERO);
        assert_eq!(sent.iter().map(|s| s.1).collect::<Vec<_>>(), ids);
        for w in sent.windows(SEND_BURST + 1) {
            assert!(w[SEND_BURST].0 - w[0].0 >= SEND_WINDOW, "{w:?}");
        }
        // Waiting for a turn is not waiting for an answer.
        assert_eq!(sent.last().unwrap().0, Duration::from_secs(12));
    }

    #[test]
    fn queued_messages_wait_out_slow_mode_per_channel() {
        let t = Instant::now();
        let other = ChannelId::new(6).unwrap();
        let slow = |secs| move |c: ChannelId| Duration::from_secs(if c == ch() { secs } else { 0 });
        let mut o = Outbox::new();
        let a = o.enqueue(ch(), "a", NOW_MS, [1; 16]).unwrap();
        let b = o.enqueue(ch(), "b", NOW_MS, [2; 16]).unwrap();
        let c = o.enqueue(other, "c", NOW_MS, [3; 16]).unwrap();
        o.after_auth_ok(NOW_MS);
        let sent = drain(&mut o, t, slow(10));
        let ms = Duration::from_millis;
        assert_eq!(sent, [(ms(0), a), (ms(0), c), (ms(10_500), b)]);
        assert!(
            o.expire(t + ms(16_000), NOW_MS, MAX_RETRY_WINDOW) == [a, c],
            "b's acknowledgement time starts when it is written"
        );
        for (n, id) in [a, b, c].into_iter().enumerate() {
            let m = MessageId::new(i64::try_from(n).unwrap() + 1).unwrap();
            o.acknowledge(Some(id), None, m);
        }
        // Sent while connected, or under a long slow mode: the server
        // answers.
        let live = o.enqueue(ch(), "live", NOW_MS, [4; 16]).unwrap();
        o.owe(live, Some(req(7)));
        assert_eq!(o.take_request(live), Some(req(7)));
        let now = t + ms(11_000);
        assert_eq!(o.next_due(now, slow(10)), Some((now, live)));
        o.after_auth_ok(NOW_MS);
        assert_eq!(
            o.next_due(now, slow(10)),
            Some((t + ms(21_000), live)),
            "cut before it was written: now it is a queued one"
        );
        assert_eq!(o.next_due(now, slow(300)), Some((now, live)));
        // Written, then cut without an answer: it does not wait for itself.
        o.frame_for(live, req(8), now).unwrap();
        o.after_auth_ok(NOW_MS);
        assert_eq!(o.next_due(now, slow(10)), Some((now, live)));
    }

    #[test]
    fn a_timed_out_message_shows_as_sending_again() {
        let t = Instant::now();
        let mut o = Outbox::new();
        let a = o.enqueue(ch(), "a", NOW_MS, [1; 16]).unwrap();
        o.frame_for(a, req(1), t).unwrap();
        o.expire(t + ACK_TIMEOUT, NOW_MS, MAX_RETRY_WINDOW);
        assert_eq!(o.after_auth_ok(NOW_MS), vec![a]);
        assert!(
            o.expire(t + ACK_TIMEOUT * 3, NOW_MS, MAX_RETRY_WINDOW)
                .is_empty(),
            "no answer is awaited before it is written"
        );
    }

    #[test]
    fn timeout_refusal_retry_and_expiry() {
        let t = Instant::now();
        let mut o = Outbox::new();
        let a = o.enqueue(ch(), "hi", NOW_MS, [1; 16]).unwrap();
        o.frame_for(a, req(1), t).unwrap();
        assert!(
            o.expire(t + Duration::from_secs(14), NOW_MS, MAX_RETRY_WINDOW)
                .is_empty()
        );
        assert_eq!(o.expire(t + ACK_TIMEOUT, NOW_MS, MAX_RETRY_WINDOW), vec![a]);
        // A failed entry is still reconcilable by a late ack.
        let m = MessageId::new(3).unwrap();
        assert!(matches!(
            o.acknowledge(None, Some(req(1)), m),
            Ack::Reconciled { .. }
        ));

        let b = o.enqueue(ch(), "x", NOW_MS, [2; 16]).unwrap();
        o.frame_for(b, req(2), t).unwrap();
        assert_eq!(o.retry(b), Err(OutboxError::InFlight));
        assert_eq!(o.refuse(req(2), Some(WsErrorCode::SlowMode)), Some(b));
        assert_eq!(o.retry(b), Ok(()));
        let day_later = NOW_MS + 25 * 3600 * 1000;
        assert_eq!(o.expire(t, day_later, MAX_RETRY_WINDOW), vec![b]);
        assert_eq!(o.retry(b), Err(OutboxError::Expired));
        o.after_auth_ok(NOW_MS);
        assert_eq!(due(&o, t), None, "expired ids are never sent");
        assert!(o.discard(b));
    }

    #[test]
    fn limits() {
        let mut o = Outbox::new();
        assert_eq!(
            o.enqueue(ch(), "  ", NOW_MS, [0; 16]),
            Err(OutboxError::Empty)
        );
        let long = "x".repeat(MAX_MESSAGE_CHARS + 1);
        assert_eq!(
            o.enqueue(ch(), &long, NOW_MS, [0; 16]),
            Err(OutboxError::TooLong)
        );
        for i in 0..MAX_OUTBOX_ENTRIES {
            let b = u8::try_from(i).unwrap();
            o.enqueue(ch(), "m", NOW_MS, [b; 16]).unwrap();
        }
        assert_eq!(
            o.enqueue(ch(), "m", NOW_MS, [200; 16]),
            Err(OutboxError::Full)
        );
        let mut big = Outbox::new();
        let chunk = "y".repeat(MAX_MESSAGE_CHARS);
        let mut n = 0_u8;
        while big.enqueue(ch(), &chunk, NOW_MS, [n; 16]).is_ok() {
            n += 1;
        }
        assert!(big.bytes() <= MAX_OUTBOX_BYTES);
    }

    #[test]
    fn echo_rows_never_leak_text_through_debug() {
        let mut o = Outbox::new();
        let a = o.enqueue(ch(), "sentinel-outbox", NOW_MS, [1; 16]).unwrap();
        let me = UserId::new(1).unwrap();
        let row = o.echo_row(a, me, &Arc::from("me")).unwrap();
        assert_eq!(row.state, RowState::Pending);
        assert!(!format!("{row:?}").contains("sentinel-outbox"));
        assert!(!format!("{o:?}").contains("sentinel-outbox"));
    }

    fn file(id: &str) -> Attachment {
        Attachment {
            id: id.into(),
            filename: "a.png".into(),
            size: 3,
            mime_type: Some("image/png".into()),
            url: None,
            width: Some(4),
            height: Some(5),
            duration_ms: None,
            waveform: None,
        }
    }

    #[test]
    fn a_message_with_files_is_held_until_its_uploads_are_done() {
        let t = Instant::now();
        let me = UserId::new(1).unwrap();
        let name: Arc<str> = Arc::from("me");
        let mut o = Outbox::new();
        assert_eq!(
            o.enqueue_held(ch(), "", None, Arc::default(), NOW_MS, [1; 16]),
            Err(OutboxError::Empty)
        );
        let a = o
            .enqueue_held(ch(), "", None, [file("")].into(), NOW_MS, [1; 16])
            .unwrap();
        assert_eq!(o.echo_row(a, me, &name).unwrap().attachments.len(), 1);
        assert!(o.frame_for(a, req(1), t).is_none());
        assert!(o.after_auth_ok(NOW_MS).is_empty());
        o.owe(a, None);
        assert_eq!(due(&o, t), None);

        assert!(o.set_held(a, Some(FailReason::UploadFailed)));
        assert_eq!(o.retry(a), Err(OutboxError::NotUploaded));
        assert!(!o.release(a, [file("u1")].into(), NOW_MS + 10));
        assert!(o.set_held(a, None));
        assert!(o.release(a, [file("u1")].into(), NOW_MS + 10));
        let f = o.frame_for(a, req(1), t).unwrap();
        assert_eq!(f.attachments, ["u1"]);
        let row = o.echo_row(a, me, &name).unwrap();
        assert_eq!(row.attachments[0].width, None, "a card until it is stored");
        let Ack::Reconciled { files, .. } =
            o.acknowledge(Some(a), None, MessageId::new(9).unwrap())
        else {
            panic!("not reconciled");
        };
        assert_eq!(files[0], file("u1"));
    }

    #[test]
    fn a_message_whose_uploads_end_late_waits_for_the_slow_mode() {
        let t = Instant::now();
        let gap = Duration::from_secs(30);
        let mut o = Outbox::new();
        let a = o
            .enqueue_held(ch(), "x", None, [file("")].into(), NOW_MS, [1; 16])
            .unwrap();
        let b = o.enqueue(ch(), "sent meanwhile", NOW_MS, [2; 16]).unwrap();
        o.owe(b, None);
        assert_eq!(o.next_due(t, |_| gap), Some((t, b)));
        o.frame_for(b, req(1), t).unwrap();
        assert!(o.release(a, [file("u1")].into(), NOW_MS + 10));
        o.owe(a, None);
        let at = t + gap + SLOW_MODE_MARGIN;
        assert_eq!(o.next_due(t, |_| gap), Some((at, a)));
        assert_eq!(due(&o, t), Some((t, a)));
    }

    #[test]
    fn a_message_is_not_sent_again_once_its_uploads_may_be_gone() {
        let t = Instant::now();
        let mut o = Outbox::new();
        let a = o
            .enqueue_held(ch(), "x", None, [file("")].into(), NOW_MS, [1; 16])
            .unwrap();
        o.release(a, [file("u1")].into(), NOW_MS + 10);
        o.frame_for(a, req(1), t).unwrap();
        o.note_sent(a);
        assert!(o.after_auth_ok(NOW_MS + 10).is_empty());
        assert!(o.hold_lapsed(NOW_MS + 10).is_empty());
        assert_eq!(o.expire(t, NOW_MS + 10, MAX_RETRY_WINDOW), vec![a]);
        assert_eq!(o.retry(a), Err(OutboxError::Expired));
    }

    #[test]
    fn a_message_never_sent_is_held_again_when_its_uploads_lapse() {
        let t = Instant::now();
        let mut o = Outbox::new();
        let hold = |o: &mut Outbox, r| {
            o.enqueue_held(ch(), "x", None, [file("")].into(), NOW_MS, [r; 16])
                .unwrap()
        };
        let (a, b) = (hold(&mut o, 1), hold(&mut o, 2));
        for id in [a, b] {
            assert!(o.release(id, [file("u1")].into(), NOW_MS + 10));
        }
        // The writer queue was full: a frame was built and went nowhere.
        o.frame_for(b, req(1), t).unwrap();
        assert_eq!(o.expire(t + ACK_TIMEOUT, NOW_MS, MAX_RETRY_WINDOW), [b]);
        assert!(o.hold_lapsed(NOW_MS + 9).is_empty());
        assert!(o.expire(t, NOW_MS + 10, MAX_RETRY_WINDOW).is_empty());
        assert_eq!(o.hold_lapsed(NOW_MS + 10), [a, b]);
        assert!(o.after_auth_ok(NOW_MS + 10).is_empty());
        for id in [a, b] {
            assert!(o.release(id, [file("u2")].into(), NOW_MS + 99));
        }
        assert!(o.after_auth_ok(NOW_MS + 11).is_empty());
        assert_eq!(due(&o, t), Some((t, a)));
        assert_eq!(o.frame_for(b, req(2), t).unwrap().attachments, ["u2"]);
    }

    #[test]
    fn a_reply_carries_its_parent_in_the_frame_and_the_echo() {
        let t = Instant::now();
        let me = UserId::new(1).unwrap();
        let name: Arc<str> = Arc::from("me");
        let parent = MessageId::new(40).unwrap();
        let mut o = Outbox::new();
        let to = ReplyTo {
            id: parent,
            ping: true,
        };
        let a = o
            .enqueue_reply(ch(), "yes", Some(to), NOW_MS, [3; 16])
            .unwrap();
        let f = o.frame_for(a, req(3), t).unwrap();
        assert_eq!(f.reply_to, Some(parent));
        assert!(f.reply_ping);
        let echo = o.echo_row(a, me, &name).unwrap();
        assert_eq!(echo.reply.as_ref().map(|r| r.id), Some(parent));

        let b = o.enqueue(ch(), "plain", NOW_MS, [4; 16]).unwrap();
        let f = o.frame_for(b, req(4), t).unwrap();
        assert_eq!(f.reply_to, None);
        assert!(!f.reply_ping);
        assert!(o.echo_row(b, me, &name).unwrap().reply.is_none());
    }

    /// The original was deleted before the reply arrived: Retry sends the
    /// text alone. Another refusal keeps the reply.
    #[test]
    fn a_reply_refused_for_its_original_is_retried_as_a_plain_message() {
        let t = Instant::now();
        let mut o = Outbox::new();
        let to = ReplyTo {
            id: MessageId::new(40).unwrap(),
            ping: true,
        };
        let a = o
            .enqueue_reply(ch(), "yes", Some(to), NOW_MS, [3; 16])
            .unwrap();
        o.frame_for(a, req(1), t).unwrap();
        o.refuse(req(1), Some(WsErrorCode::SlowMode));
        o.retry(a).unwrap();
        assert!(o.frame_for(a, req(2), t).unwrap().reply_to.is_some());
        o.refuse(req(2), Some(WsErrorCode::BadRequest));
        o.retry(a).unwrap();
        let f = o.frame_for(a, req(3), t).unwrap();
        assert_eq!((f.reply_to, f.content.as_str()), (None, "yes"));
    }

    /// An unsent message shows when it was written, on the server's clock.
    #[test]
    fn an_echo_has_a_time() {
        let mut o = Outbox::new();
        let a = o.enqueue(ch(), "hi", NOW_MS, [1; 16]).unwrap();
        let echo = o.echo_row(a, UserId::new(1).unwrap(), &"me".into());
        assert_eq!(&*echo.unwrap().timestamp, "2027-01-15T08:00:00Z");
    }

    #[derive(Default)]
    struct Kept(std::sync::Mutex<Vec<Vec<StoredSend>>>);

    impl UnsentSink for Kept {
        fn save(&self, sends: Vec<StoredSend>) {
            self.0.lock().unwrap().push(sends);
        }
    }

    #[test]
    fn what_the_last_run_left_waits_for_the_user_and_changes_are_kept() {
        let kept = Arc::new(Kept::default());
        let left = |n: u8, text: &str| StoredSend {
            id: ClientMessageId::new(1_800_000_000_000, [n; 16]).unwrap(),
            channel: ChannelId::new(5).unwrap(),
            content: Arc::from(text),
            reply: None,
        };
        let mut o = Outbox::new();
        o.restore(Unsent {
            seed: vec![left(1, "a"), left(1, "twice"), left(2, " "), left(3, "b")],
            sink: kept.clone(),
        });
        assert_eq!(o.len(), 2, "a repeated id and an empty text are left out");
        assert!(o.after_auth_ok(NOW_MS).is_empty(), "never sent by itself");
        let t = Instant::now();
        assert_eq!(due(&o, t), None);
        assert!(o.unwritten().is_empty());
        assert!(kept.0.lock().unwrap().is_empty());

        o.retry(left(1, "").id).unwrap();
        o.after_auth_ok(NOW_MS);
        assert_eq!(due(&o, t), Some((t, left(1, "").id)));
        assert!(o.discard(left(3, "").id));
        let new = o
            .enqueue(ChannelId::new(5).unwrap(), "c", 1_800_000_000_001, [9; 16])
            .unwrap();
        o.acknowledge(Some(left(1, "").id), None, MessageId::new(70).unwrap());
        let kept = kept.0.lock().unwrap();
        let ids: Vec<Vec<_>> = kept
            .iter()
            .map(|k| k.iter().map(|s| s.id).collect())
            .collect();
        assert_eq!(
            ids,
            [vec![left(1, "").id], vec![left(1, "").id, new], vec![new]]
        );
        assert!(!format!("{:?}", kept[2]).contains("\"c\""));
    }

    #[test]
    fn a_message_with_files_is_not_kept_without_them() {
        let kept = Arc::new(Kept::default());
        let mut o = Outbox::new();
        o.restore(Unsent {
            seed: Vec::new(),
            sink: kept.clone(),
        });
        let a = o
            .enqueue_held(ch(), "look", None, [file("")].into(), NOW_MS, [1; 16])
            .unwrap();
        let b = o.enqueue(ch(), "plain", NOW_MS, [2; 16]).unwrap();
        assert!(o.release(a, [file("u1")].into(), NOW_MS + 10));
        o.discard(b);
        let ids: Vec<Vec<_>> = kept
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|k| k.iter().map(|s| s.id).collect())
            .collect();
        assert_eq!(ids, [vec![], vec![b], vec![]]);
    }
}
