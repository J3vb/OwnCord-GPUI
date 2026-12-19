//! The session side of message actions: edit, delete, reactions and pins
//! (see [`crate::actions`]), and the rechecks of reaction totals that
//! [`crate::state`] asks for after a history page lands.

use std::sync::Arc;

use owncord_proto::payloads::{
    ChatDelete, ChatEdit, ChatPinned, MessagePage, ReactionAction, ReactionAdd, ReactionRemove,
    ReactionTarget, ReactionUpdate, message_too_long, reaction_is_valid,
};
use owncord_proto::{ChannelId, MessageId, RequestId};
use owncord_transport::TransportError;
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::{Live, Task, write};
use crate::actions::{ActionOutcome, MessageAction, Waits};
use crate::delta::WindowKey;
use crate::error::ApiError;
use crate::history::HistoryQuery;
use crate::rows::MessageRow;
use crate::state::RecheckTicket;

/// A finished REST call of a message action, or a recheck read.
#[derive(Debug)]
pub(super) enum ActResult {
    /// A pin or unpin call ended.
    Pinned {
        pin: ChatPinned,
        result: Result<(), ApiError>,
        reply: oneshot::Sender<ActionOutcome>,
    },
    /// A row read again for its reactions.
    Recheck {
        ticket: RecheckTicket,
        result: Result<MessagePage, ApiError>,
    },
}

/// How a failed REST call reads to the user: a status the server chose is
/// a refusal; anything else may or may not have reached it.
fn rest_outcome(e: &ApiError) -> ActionOutcome {
    match e {
        ApiError::Transport(TransportError::Http { status, .. }) if *status < 500 => {
            ActionOutcome::Refused(None)
        }
        _ => ActionOutcome::Unconfirmed,
    }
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
                // Already as asked (a double click): nothing to send, and a
                // refusal could not undo a reaction this did not add.
                let want = action == ReactionAction::Add;
                if self
                    .domain
                    .own_reaction(WindowKey(channel), message, &emoji)
                    == Some(want)
                {
                    let _ = reply.send(ActionOutcome::Done);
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
                })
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
        let history = Arc::clone(&self.history);
        let tx = self.act_tx.clone();
        self.aux.spawn(async move {
            let result = history.set_pinned(channel, message, pinned).await;
            let pin = ChatPinned {
                message_id: message,
                channel_id: channel,
                pinned,
            };
            // A separate task may wait for room; the session never does.
            let _ = tx.send(ActResult::Pinned { pin, result, reply }).await;
        });
    }

    pub(super) fn load_pins(
        &mut self,
        channel: ChannelId,
        reply: oneshot::Sender<Result<Vec<Arc<MessageRow>>, ApiError>>,
    ) {
        let history = Arc::clone(&self.history);
        self.aux.spawn(async move {
            let rows = history.pins(channel).await.map(|page| {
                page.messages
                    .iter()
                    .filter(|m| m.channel_id == channel)
                    .map(|m| Arc::new(MessageRow::from_wire(m)))
                    .collect()
            });
            let _ = reply.send(rows);
        });
    }

    pub(super) fn on_act_result(&mut self, r: ActResult) {
        match r {
            ActResult::Pinned { pin, result, reply } => {
                let outcome = match &result {
                    // The caller's own pin applies at once, whether or not
                    // its `chat_pinned` reaches this socket.
                    Ok(()) => {
                        let d = self.domain.apply_chat_pinned(&pin);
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
                if let Some(t) = next {
                    self.recheck(t);
                }
            }
        }
        while self.aux.try_join_next().is_some() {}
    }

    pub(super) fn on_reaction_update(&mut self, r: &ReactionUpdate) {
        let d = self.domain.apply_reaction_update(r);
        self.emit(d);
        if self.domain.me().is_some_and(|me| me.id == r.user_id) {
            self.actions.reacted(r.message_id, &r.emoji, r.action);
        }
    }

    /// The server refused an action: an optimistic reaction is undone.
    pub(super) fn undo_refused(&mut self, waits: Waits) {
        if let Waits::React {
            channel,
            message,
            emoji,
            action,
        } = waits
        {
            let inverse = match action {
                ReactionAction::Add => ReactionAction::Remove,
                ReactionAction::Remove => ReactionAction::Add,
            };
            let d = self
                .domain
                .apply_own_reaction(WindowKey(channel), message, &emoji, inverse);
            self.emit(d);
        }
    }

    /// Reads again the rows a landed page left uncertain.
    pub(super) fn start_rechecks(&mut self) {
        for t in self.domain.take_rechecks() {
            self.recheck(t);
        }
    }

    fn recheck(&mut self, ticket: RecheckTicket) {
        let history = Arc::clone(&self.history);
        let tx = self.act_tx.clone();
        let query = HistoryQuery::Message(ticket.message);
        self.aux.spawn(async move {
            let result = history.fetch(ticket.window.0, query).await;
            let _ = tx.send(ActResult::Recheck { ticket, result }).await;
        });
    }
}
