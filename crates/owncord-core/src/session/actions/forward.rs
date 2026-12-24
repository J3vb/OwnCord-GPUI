//! The session side of forwarding: one frame per target, and the text the
//! user sends along as a message of its own. Neither goes through the
//! outbox: the caller waits for the answer and retries with the same id.

use crate::session::{ActionOutcome, Live, Task, Waits, write};
use owncord_proto::payloads::{ChatForward, ChatForwardOk, ChatSend, MAX_MESSAGE_CHARS};
use owncord_proto::{ChannelId, ClientMessageId, MessageId, RequestId};
use tokio::sync::oneshot;
use tokio::time::Instant;

/// One step of forwarding a message to one target.
#[derive(Clone, PartialEq, Eq)]
pub enum ForwardAction {
    /// Copy the message.
    Copy {
        /// The message.
        message: MessageId,
        /// The target channel or DM.
        to: ChannelId,
        /// The copy's id, kept for a retry (see
        /// [`crate::SessionCommand::NewMessageId`]).
        id: ClientMessageId,
    },
    /// Send the user's own text after the copy.
    Note {
        /// The target channel or DM.
        to: ChannelId,
        /// The text's id, kept for a retry.
        id: ClientMessageId,
        /// The text.
        text: String,
    },
}

impl std::fmt::Debug for ForwardAction {
    /// Never the text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Copy { message, to, id } => f
                .debug_struct("Copy")
                .field("message", message)
                .field("to", to)
                .field("id", id)
                .finish(),
            Self::Note { to, id, text } => f
                .debug_struct("Note")
                .field("to", to)
                .field("id", id)
                .field("text_len", &text.len())
                .finish(),
        }
    }
}

impl Task {
    pub(in crate::session) fn forward_act(
        &mut self,
        live: Option<&Live>,
        request: RequestId,
        action: ForwardAction,
        reply: oneshot::Sender<ActionOutcome>,
    ) {
        let live = live.filter(|_| self.actions.has_room());
        let sent = live.is_some_and(|live| match action {
            ForwardAction::Copy { message, to, id } => {
                let frame = ChatForward {
                    client_message_id: id,
                    channel_id: to,
                    message_id: message,
                };
                write(live, Some(request), &frame)
            }
            ForwardAction::Note { to, id, text } => {
                text.chars().count() <= MAX_MESSAGE_CHARS && {
                    let frame = ChatSend {
                        channel_id: to,
                        content: text,
                        reply_to: None,
                        reply_ping: false,
                        attachments: Vec::new(),
                        client_message_id: Some(id),
                        sticker_id: None,
                    };
                    write(live, Some(request), &frame)
                }
            }
        });
        if sent {
            self.actions
                .add(request, Waits::Reply, Instant::now(), reply);
        } else {
            let _ = reply.send(ActionOutcome::NotSent);
        }
    }

    /// The copy is stored. It counts for slow mode as any message does.
    pub(in crate::session) fn on_forwarded(
        &mut self,
        ok: &ChatForwardOk,
        request: Option<RequestId>,
    ) {
        let d = self.domain.wrote(ok.channel_id, ok.message_id);
        self.emit(d.into_iter().collect());
        if !ok.deduplicated {
            let d = self.domain.start_slow_mode(ok.channel_id, Instant::now());
            self.emit(d);
        }
        self.reply_arrived(request);
    }

    /// The direct reply to `request` arrived.
    pub(in crate::session) fn reply_arrived(&mut self, request: Option<RequestId>) {
        if let Some(r) = request {
            self.actions.answered(r);
        }
    }
}
