//! The session side of polls: post, vote and end (see [`crate::polls`]).
//! Nothing is shown before the server answers: the poll arrives as its
//! `chat_message` and every count as a `poll_update`.

use owncord_proto::payloads::{
    PollCreate, PollCreateOk, PollEnd, PollEndOk, PollUpdate, PollVote, PollVoteOk,
};
use owncord_proto::{ClientMessageId, RequestId};
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::{Live, Task, random_bytes, write};
use crate::actions::{ActionOutcome, Waits};
use crate::polls::PollAction;

impl Task {
    pub(super) fn poll_act(
        &mut self,
        live: Option<&Live>,
        request: RequestId,
        action: PollAction,
        reply: oneshot::Sender<ActionOutcome>,
    ) {
        let Some(live) = live.filter(|_| self.actions.has_room()) else {
            let _ = reply.send(ActionOutcome::NotSent);
            return;
        };
        let sent = match action {
            PollAction::Create { channel, id, draft } => {
                draft.is_valid() && {
                    let frame = PollCreate {
                        client_message_id: id,
                        channel_id: channel,
                        question: draft.question.trim().to_owned(),
                        answers: draft.wire_answers(),
                        duration_hours: draft.hours,
                        allow_multiselect: draft.multi,
                    };
                    write(live, Some(request), &frame)
                }
            }
            PollAction::Vote { message, answers } => {
                let frame = PollVote {
                    message_id: message,
                    answer_ids: answers,
                };
                write(live, Some(request), &frame)
            }
            PollAction::End { message } => {
                let frame = PollEnd {
                    message_id: message,
                };
                write(live, Some(request), &frame)
            }
        };
        if sent {
            self.actions
                .add(request, Waits::Reply, Instant::now(), reply);
        } else {
            let _ = reply.send(ActionOutcome::NotSent);
        }
    }

    /// A new id for a message that is not kept in the outbox, on the
    /// server's clock: the server refuses one that looks too old.
    pub(super) fn new_message_id(&self) -> Option<ClientMessageId> {
        let floor = self.domain.capabilities().message_retry_floor_ms;
        ClientMessageId::new(self.server_now_ms().max(floor), random_bytes())
    }

    pub(super) fn on_poll_update(&mut self, u: &PollUpdate) {
        let d = self.domain.apply_poll_update(u);
        self.emit(d);
    }

    pub(super) fn on_poll_created(&mut self, ok: &PollCreateOk, request: Option<RequestId>) {
        // A poll counts for slow mode as any message does.
        if !ok.deduplicated {
            let d = self.domain.start_slow_mode(ok.channel_id, Instant::now());
            self.emit(d);
        }
        self.reply_arrived(request);
    }

    pub(super) fn on_poll_ended(&mut self, _: PollEndOk, request: Option<RequestId>) {
        self.reply_arrived(request);
    }

    /// The vote is stored: the row shows it before the caller hears so.
    pub(super) fn on_poll_voted(&mut self, ok: &PollVoteOk, request: Option<RequestId>) {
        let d = self.domain.apply_poll_vote_ok(ok);
        self.emit(d);
        self.reply_arrived(request);
    }
}
