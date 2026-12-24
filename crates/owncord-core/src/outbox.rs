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

use crate::rows::FailReason;
use owncord_proto::payloads::ChatSend;
use owncord_proto::{ChannelId, ClientMessageId, MessageId, RequestId, WsErrorCode};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

mod echo;
mod enqueue;
mod entry;
mod held;
mod unsent;

pub use entry::Ack;
use entry::{Entry, EntryState};
pub use unsent::{StoredSend, Unsent, UnsentSink};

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
    pub fn remint(
        &mut self,
        millis: u64,
        random: impl Fn() -> [u8; 16],
    ) -> Vec<(ClientMessageId, ClientMessageId, ChannelId)> {
        let mut out = Vec::new();
        for e in &mut self.entries {
            if e.sent || e.held || !e.files.is_empty() || e.state != EntryState::Pending {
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
}

#[cfg(test)]
mod tests;
