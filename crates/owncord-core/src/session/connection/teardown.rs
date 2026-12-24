//! The end of a session: the final frames, and the answers of what will not run.

use super::socket::join_all;
use crate::session::{
    ConnectionState, LeaveOutcome, Live, Outbound, SessionCommand, SessionExit, Task,
    new_request_id, write,
};
use owncord_proto::ClientFrame;
use owncord_proto::payloads::{MarkRead, VoiceLeaveRequest};
use std::sync::atomic::Ordering;
use tokio::sync::oneshot;

impl Task {
    /// Teardown and terminal path: answers final commands until `Close`.
    /// When `kill` fires it stops waiting, aborts every task it owns and
    /// joins them.
    pub(in crate::session) async fn drain(mut self, live: Option<Live>) -> SessionExit {
        let mut live = live;
        let kill = self.kill.clone();
        while self.close_reply.is_none() {
            // A clone, so the `reserve` arm does not borrow `self`.
            let voice_room = self.voice_tx.clone();
            let backlog = self.voice_backlog();
            // Cancel safety: `cancelled` and `mpsc::Receiver::recv` are
            // cancel-safe; `Sender::reserve` only loses its place in the
            // queue.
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
                permit = voice_room.reserve(), if backlog => {
                    self.on_voice_room(permit);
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
                SessionCommand::Note { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                SessionCommand::Privacy { reply, .. } => {
                    let _ = reply.send(Err(crate::error::ApiError::Unavailable));
                }
                SessionCommand::AgeConsent { reply, .. }
                | SessionCommand::ManageChannels { reply, .. } => {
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
    pub(in crate::session) fn queue_leave(
        &mut self,
        live: Option<&Live>,
        reply: Option<oneshot::Sender<LeaveOutcome>>,
    ) {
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
}
