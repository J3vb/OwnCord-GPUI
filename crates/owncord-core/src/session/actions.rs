//! The session side of message actions: edit, delete, reactions and pins
//! (see `pending`), and the rechecks of reaction totals that
//! [`crate::state`] asks for after a history page lands.

use super::{Live, Task, write};
use crate::delta::WindowKey;
use crate::error::ApiError;
use crate::history::HistoryQuery;
use crate::rows::MessageRow;
use crate::state::RecheckTicket;
use owncord_proto::payloads::{
    ChatDelete, ChatEdit, ChatPinned, MarkUnread, MessagePage, ReactionAction, ReactionAdd,
    ReactionRemove, ReactionTarget, ReactionUpdate, ReactionUser, message_too_long,
    reaction_is_valid,
};
use owncord_proto::{ChannelId, MessageId, RequestId, RestErrorCode, WsErrorCode};
use owncord_transport::TransportError;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::time::Instant;

mod forum_posts;
mod forward;
mod pending;
mod polls;
mod threads;

pub(crate) use forum_posts::PendingPosts;
pub use forum_posts::{NewPost, POST_TIMEOUT, PostOutcome, PostReply};
pub use forward::ForwardAction;
pub use pending::{ACTION_TIMEOUT, ActionOutcome, CallAction, MAX_PENDING_ACTIONS, MessageAction};
pub(crate) use pending::{PendingActions, Waits};
pub use polls::{PollAction, PollDraft, PollProblem};
pub(in crate::session) use threads::ThreadsReply;
pub use threads::{ThreadAction, auto_archive_is_valid, thread_name_is_valid};

/// Pin calls running at once; one past it is not sent.
pub(super) const MAX_ACTION_CALLS: usize = 4;

/// Side reads (pins, one message, threads) running at once; the rest wait.
pub(super) const MAX_READ_CALLS: usize = 4;

/// Reads of who reacted running at once, apart from the other reads.
pub(super) const MAX_HOVER_CALLS: usize = 2;

/// The longest a read waits for a slot.
const SLOT_WAIT: Duration = Duration::from_secs(10);

/// Recheck reads running at once; the rest wait their turn.
pub(super) const MAX_RECHECK_CALLS: usize = 2;

/// A recheck read that failed waits this long per earlier attempt.
const RECHECK_RETRY_DELAY: Duration = Duration::from_secs(2);

/// A slot among `calls`, waited for; `None` after [`SLOT_WAIT`].
pub(super) async fn slot(calls: Arc<Semaphore>) -> Option<OwnedSemaphorePermit> {
    tokio::time::timeout(SLOT_WAIT, calls.acquire_owned())
        .await
        .ok()?
        .ok()
}

/// The limits on [`MAX_ACTION_CALLS`] and [`MAX_RECHECK_CALLS`].
pub(super) fn call_limits() -> (Arc<Semaphore>, Arc<Semaphore>) {
    (
        Arc::new(Semaphore::new(MAX_ACTION_CALLS)),
        Arc::new(Semaphore::new(MAX_RECHECK_CALLS)),
    )
}

/// A finished REST call of a message action, or a recheck read.
#[derive(Debug)]
pub(super) enum ActResult {
    /// A pin or unpin call ended.
    Pinned {
        pin: ChatPinned,
        /// The window's change number when the call started.
        since: Option<u64>,
        result: Result<(), ApiError>,
        reply: oneshot::Sender<ActionOutcome>,
    },
    /// A row read again for its reactions.
    Recheck {
        ticket: RecheckTicket,
        result: Result<MessagePage, ApiError>,
    },
    /// A thread read by id.
    Thread {
        id: ChannelId,
        result: Result<Box<owncord_proto::payloads::ThreadInfo>, ApiError>,
        since: u64,
        reply: Option<oneshot::Sender<crate::delta::JumpLanding>>,
    },
    /// A page of a channel's threads.
    Threads {
        channel: ChannelId,
        query: crate::history::ThreadQuery,
        result: Result<owncord_proto::payloads::ThreadPage, ApiError>,
        reply: super::actions::ThreadsReply,
        since: u64,
    },
}

/// How a failed REST call reads to the user: a status the server chose is
/// a refusal, with the code the socket would have used for it; anything else
/// may or may not have reached it.
fn rest_outcome(e: &ApiError) -> ActionOutcome {
    let ApiError::Transport(TransportError::Http { status, api_code }) = e else {
        return ActionOutcome::Unconfirmed;
    };
    let code = match status {
        _ if *api_code == Some(RestErrorCode::TimedOut) => Some(WsErrorCode::TimedOut),
        403 => Some(WsErrorCode::Forbidden),
        404 => Some(WsErrorCode::NotFound),
        429 => Some(WsErrorCode::RateLimited),
        500.. => return ActionOutcome::Unconfirmed,
        _ => None,
    };
    ActionOutcome::Refused(code)
}

impl Task {
    pub(super) fn act(
        &mut self,
        live: Option<&Live>,
        request: RequestId,
        channel: ChannelId,
        message: MessageId,
        action: MessageAction,
        reply: oneshot::Sender<ActionOutcome>,
    ) {
        if let MessageAction::Pin { pinned } = action {
            self.pin(channel, message, pinned, reply);
            return;
        }
        let Some(live) = live.filter(|_| self.actions.has_room()) else {
            let _ = reply.send(ActionOutcome::NotSent);
            return;
        };
        let waits = match action {
            MessageAction::Edit { content } => {
                if message_too_long(&content) {
                    let _ = reply.send(ActionOutcome::NotSent);
                    return;
                }
                let frame = ChatEdit {
                    message_id: message,
                    content,
                };
                write(live, Some(request), &frame).then_some(Waits::Edit(message))
            }
            MessageAction::Delete => {
                let frame = ChatDelete {
                    message_id: message,
                };
                write(live, Some(request), &frame).then_some(Waits::Delete(message))
            }
            MessageAction::React { emoji, action } => {
                if !reaction_is_valid(&emoji) {
                    let _ = reply.send(ActionOutcome::NotSent);
                    return;
                }
                // Already as asked (a double click): nothing to send. While
                // a change of it waits, the latest one sent is what was
                // asked (an older echo may have moved the row's flag back),
                // and its answer decides.
                let duplicate = match self.actions.latest_react(message, &emoji) {
                    Some(last) => (last == action).then_some(ActionOutcome::Unconfirmed),
                    None => (self
                        .domain
                        .own_reaction(WindowKey(channel), message, &emoji)
                        == Some(action == ReactionAction::Add))
                    .then_some(ActionOutcome::Done),
                };
                if let Some(outcome) = duplicate {
                    let _ = reply.send(outcome);
                    return;
                }
                let target = ReactionTarget {
                    message_id: message,
                    emoji,
                };
                let sent = match action {
                    ReactionAction::Add => write(live, Some(request), &ReactionAdd(target.clone())),
                    ReactionAction::Remove => {
                        write(live, Some(request), &ReactionRemove(target.clone()))
                    }
                };
                let mark = self.domain.change_number(WindowKey(channel));
                if sent {
                    // Shown at once; undone if the server refuses it.
                    let d = self.domain.apply_own_reaction(
                        WindowKey(channel),
                        message,
                        &target.emoji,
                        action,
                    );
                    self.emit(d);
                }
                sent.then_some(Waits::React {
                    channel,
                    message,
                    emoji: target.emoji,
                    action,
                    mark,
                })
            }
            MessageAction::MarkUnread => {
                let frame = MarkUnread {
                    channel_id: channel,
                    message_id: message,
                };
                let sent = write(live, Some(request), &frame);
                if sent {
                    self.domain.hold_unread(channel);
                }
                sent.then_some(Waits::MarkUnread { channel, message })
            }
            MessageAction::Pin { .. } => None,
        };
        match waits {
            Some(w) => self.actions.add(request, w, Instant::now(), reply),
            None => {
                let _ = reply.send(ActionOutcome::NotSent);
            }
        }
    }

    fn pin(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        pinned: bool,
        reply: oneshot::Sender<ActionOutcome>,
    ) {
        // One pin call per message at a time: two overlapping calls would
        // leave no order to settle their results by.
        if self.pinning.contains(&message) {
            let _ = reply.send(ActionOutcome::NotSent);
            return;
        }
        let Ok(permit) = Arc::clone(&self.action_calls).try_acquire_owned() else {
            let _ = reply.send(ActionOutcome::NotSent);
            return;
        };
        self.pinning.insert(message);
        let since = self.domain.change_number(WindowKey(channel));
        let history = Arc::clone(&self.history);
        let tx = self.act_tx.clone();
        self.aux.spawn(async move {
            let result = history.set_pinned(channel, message, pinned).await;
            drop(permit);
            let pin = ChatPinned {
                message_id: message,
                channel_id: channel,
                pinned,
            };
            // A separate task may wait for room; the session never does.
            let _ = tx
                .send(ActResult::Pinned {
                    pin,
                    since,
                    result,
                    reply,
                })
                .await;
        });
    }

    pub(super) fn load_pins(
        &mut self,
        channel: ChannelId,
        reply: oneshot::Sender<Result<Vec<Arc<MessageRow>>, ApiError>>,
    ) {
        let calls = Arc::clone(&self.read_calls);
        let history = Arc::clone(&self.history);
        self.aux.spawn(async move {
            let Some(permit) = slot(calls).await else {
                let _ = reply.send(Err(ApiError::Transport(TransportError::Closed)));
                return;
            };
            let result = history.pins(channel).await;
            drop(permit);
            let rows = result.map(|page| {
                page.messages
                    .iter()
                    .filter(|m| m.channel_id == channel)
                    .map(|m| Arc::new(MessageRow::from_wire(m)))
                    .collect()
            });
            let _ = reply.send(rows);
        });
    }

    pub(super) fn load_message(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        reply: oneshot::Sender<Result<Option<Arc<MessageRow>>, ApiError>>,
    ) {
        let calls = Arc::clone(&self.read_calls);
        let query = HistoryQuery::Message(message);
        let read = self.history.fetch(channel, query);
        self.aux.spawn(async move {
            let Some(permit) = slot(calls).await else {
                let _ = reply.send(Err(ApiError::Transport(TransportError::Closed)));
                return;
            };
            let result = read.await;
            drop(permit);
            let row = result.map(|page| {
                (page.messages.iter())
                    .find(|m| m.channel_id == channel && m.id == message)
                    .map(|m| Arc::new(MessageRow::from_wire(m)))
            });
            let _ = reply.send(row);
        });
    }

    pub(super) fn load_reaction_users(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        emoji: &str,
        reply: oneshot::Sender<Result<Vec<ReactionUser>, ApiError>>,
    ) {
        let calls = Arc::clone(&self.hover_calls);
        let read = self.history.reaction_users(channel, message, emoji);
        self.aux.spawn(async move {
            let Some(permit) = slot(calls).await else {
                let _ = reply.send(Err(ApiError::Transport(TransportError::Closed)));
                return;
            };
            // The tooltip closed while the read waited.
            if reply.is_closed() {
                return;
            }
            let result = read.await;
            drop(permit);
            let _ = reply.send(result.map(|r| r.users));
        });
    }

    pub(super) fn on_act_result(&mut self, r: ActResult) {
        match r {
            ActResult::Pinned {
                pin,
                since,
                result,
                reply,
            } => {
                self.pinning.remove(&pin.message_id);
                let outcome = match &result {
                    // The caller's own pin applies at once, whether or not
                    // its `chat_pinned` reaches this socket, unless a pin
                    // change of the message came since it started.
                    Ok(()) => {
                        let d = self.domain.apply_own_pin(&pin, since);
                        self.emit(d);
                        ActionOutcome::Done
                    }
                    Err(e) => rest_outcome(e),
                };
                let _ = reply.send(outcome);
            }
            ActResult::Recheck { ticket, result } => {
                let (d, next) = self
                    .domain
                    .finish_recheck(ticket, result.as_ref().map_err(|_| ()));
                self.emit(d);
                self.rechecking.remove(&(ticket.window, ticket.message));
                if let Some(t) = next {
                    self.recheck(t);
                }
            }
            ActResult::Thread {
                id,
                result,
                since,
                reply,
            } => self.on_thread_read(id, result, since, reply),
            ActResult::Threads {
                channel,
                query,
                result,
                reply,
                since,
            } => self.on_threads_read(channel, &query, result, reply, since),
        }
        while self.aux.try_join_next().is_some() {}
    }

    pub(super) fn on_reaction_update(&mut self, r: &ReactionUpdate) {
        let Some(action) = r.action else {
            // A change only a newer server knows: read the row's totals.
            self.domain
                .queue_recheck(WindowKey(r.channel_id), r.message_id);
            return self.start_rechecks();
        };
        let d = self.domain.apply_reaction_update(r);
        self.emit(d);
        if self.domain.me().is_some_and(|me| me.id == r.user_id) {
            self.actions.reacted(r.message_id, &r.emoji, action);
        } else if self.replay.resuming(self.clock.now_ms()) {
            // A replayed change may already be in a page read during the
            // gap: the row's totals are read again.
            self.domain
                .queue_recheck(WindowKey(r.channel_id), r.message_id);
            self.start_rechecks();
        }
    }

    /// The server refused an action. An optimistic reaction is forgotten,
    /// and shown undone when it is the only change of that emoji waiting
    /// (with others in flight the inverse could land on the wrong state);
    /// the row is read again either way, since another device may have made
    /// the same change.
    pub(super) fn undo_refused(&mut self, waits: Waits) {
        if let Waits::MarkUnread { channel, .. } = waits {
            let d = self.domain.release_unread(channel);
            self.emit(d);
            return;
        }
        if let Waits::React {
            channel,
            message,
            emoji,
            action,
            mark,
        } = waits
        {
            let invert = !self.actions.reacting(message, &emoji);
            let d = self.domain.undo_own_reaction(
                WindowKey(channel),
                message,
                &emoji,
                action,
                mark,
                invert,
            );
            self.emit(d);
            self.domain.queue_recheck(WindowKey(channel), message);
            self.start_rechecks();
        }
    }

    /// Reactions that got no answer keep their optimistic change: their rows
    /// are read again, now when `live`, else after the reconnect's
    /// revalidation.
    pub(super) fn recheck_unanswered(&mut self, ended: Vec<Waits>, live: bool) {
        for w in ended {
            if let Waits::MarkUnread { channel, .. } = w {
                let d = self.domain.release_unread(channel);
                self.emit(d);
            }
            if let Waits::React {
                channel, message, ..
            } = w
            {
                self.domain.queue_recheck(WindowKey(channel), message);
            }
        }
        if live {
            self.start_rechecks();
        }
    }

    /// Reads again the rows a landed page left uncertain.
    pub(super) fn start_rechecks(&mut self) {
        for t in self.domain.take_rechecks() {
            self.recheck(t);
        }
    }

    /// Reads a row again, at most [`MAX_RECHECK_CALLS`] reads at once; a
    /// retry waits longer each time.
    fn recheck(&mut self, ticket: RecheckTicket) {
        if !self.rechecking.insert((ticket.window, ticket.message)) {
            return;
        }
        let history = Arc::clone(&self.history);
        let calls = Arc::clone(&self.recheck_calls);
        let tx = self.act_tx.clone();
        let query = HistoryQuery::Message(ticket.message);
        let delay = RECHECK_RETRY_DELAY * u32::from(ticket.attempt().saturating_sub(1));
        self.aux.spawn(async move {
            tokio::time::sleep(delay).await;
            let Ok(permit) = calls.acquire_owned().await else {
                return;
            };
            let result = history.fetch(ticket.window.0, query).await;
            drop(permit);
            let _ = tx.send(ActResult::Recheck { ticket, result }).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A refused pin keeps the reason, so the user can be told what is wrong.
    #[test]
    fn a_rest_refusal_keeps_its_reason() {
        let http =
            |status, api_code| ApiError::Transport(TransportError::Http { status, api_code });
        let refused = ActionOutcome::Refused;
        for (status, api_code, outcome) in [
            (403, None, refused(Some(WsErrorCode::Forbidden))),
            (
                403,
                Some(RestErrorCode::TimedOut),
                refused(Some(WsErrorCode::TimedOut)),
            ),
            (404, None, refused(Some(WsErrorCode::NotFound))),
            (429, None, refused(Some(WsErrorCode::RateLimited))),
            (400, None, refused(None)),
            (502, None, ActionOutcome::Unconfirmed),
        ] {
            assert_eq!(rest_outcome(&http(status, api_code)), outcome, "{status}");
        }
    }
}
