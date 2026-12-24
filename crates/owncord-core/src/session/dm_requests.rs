//! DM message requests in the session (D-135): the inbox read at every
//! connection, the `dm_request` frame, and a recipient's decision. Kept out
//! of the main dispatch like `server_frames` (and for the same reason: the
//! lanes that touch `session.rs` do not collide in it).

use std::sync::Arc;

use owncord_proto::payloads::{DmList, DmRequest, DmRequestList, DmRequestState};
use owncord_proto::{ChannelId, DecodeError, DmRequestId, Envelope, UserId};
use tokio::sync::oneshot;

use super::server_frames::with_retries;
use super::{DmDone, Task, decode};
use crate::dm_api::RequestDecision;
use crate::dm_requests::RequestRead;
use crate::error::ApiError;

/// An inbox read finished.
pub(super) struct RequestsRead {
    read: RequestRead,
    list: Result<DmRequestList, ApiError>,
}

/// What a decision's reply carries: the request's DM for an accept, `None`
/// when it was accepted but the DM is not in the list yet.
pub(super) type DecisionReply = oneshot::Sender<Result<Option<ChannelId>, ApiError>>;

/// A decision was answered.
pub(super) struct RequestDecided {
    id: DmRequestId,
    /// The DM an accept opens.
    channel: Option<ChannelId>,
    /// The decision blocks the sender (`None` inside: not held any more).
    block: Option<Option<UserId>>,
    /// The DM close count when the route was called.
    closes: u64,
    result: Result<(), ApiError>,
    /// The DM list read after an accepted request (the DM, with its held
    /// message as the last line).
    dms: Option<Result<DmList, ApiError>>,
    reply: DecisionReply,
}

/// A request the server no longer has waiting: 409 (decided elsewhere, or
/// by an earlier call whose answer was lost) or 404 (gone, or not ours).
fn is_gone(e: &ApiError) -> bool {
    matches!(e.status(), Some(404 | 409))
}

impl Task {
    /// Reads the inbox. `dm_request` is unsequenced and never replayed, so
    /// this runs at every connection (a `ready`, and a resumed `auth_ok`
    /// that gets none) and on the viewer's Retry. A read a newer one or a
    /// frame overtook does not undo them ([`crate::dm_requests::RequestState`]).
    pub(super) fn start_request_read(&mut self) {
        let (read, d) = self.domain.begin_request_read();
        self.emit(d);
        let dms = Arc::clone(&self.dms);
        let tx = self.dm_tx.clone();
        self.aux.spawn(async move {
            let list = with_retries(|| dms.list_requests()).await;
            // A separate task may wait for room; the session never does.
            let _ = tx
                .send(DmDone::RequestRead(Box::new(RequestsRead { read, list })))
                .await;
        });
    }

    pub(super) fn finish_request_read(&mut self, done: RequestsRead) {
        match &done.list {
            Ok(list) => {
                let d = self.domain.apply_request_list(done.read, list);
                self.emit(d);
            }
            Err(e) => {
                tracing::debug!(error = %e, "the message requests were not read");
                let d = self.domain.request_read_failed(done.read);
                self.emit(d);
            }
        }
    }

    /// `dm_request`.
    pub(super) fn dispatch_dm_request(&mut self, env: &Envelope<'_>) -> Result<(), DecodeError> {
        let r: DmRequest = decode(env)?;
        // Blocked from the inbox of another device: the list moved.
        if r.state == DmRequestState::Blocked {
            self.start_block_read();
        }
        let d = self.domain.apply_dm_request(&r);
        self.emit(d);
        Ok(())
    }

    /// Decides a waiting request over REST. An accept needs the request's
    /// DM, which only the held row knows, so an accept of a request this
    /// session no longer holds is answered as gone without a call.
    pub(super) fn start_decide_request(
        &mut self,
        id: DmRequestId,
        decision: RequestDecision,
        reply: DecisionReply,
    ) {
        let held = self.domain.request(id);
        let channel = held.as_ref().map(|r| r.channel);
        let sender = held.map(|r| r.sender.id);
        if decision == RequestDecision::Accept && channel.is_none() {
            let gone = owncord_transport::TransportError::Http {
                status: 404,
                api_code: None,
            };
            let _ = reply.send(Err(ApiError::Transport(gone)));
            return;
        }
        if let Some(sender) = sender.filter(|_| decision == RequestDecision::Block) {
            self.domain.begin_block_write(sender);
        }
        let dms = Arc::clone(&self.dms);
        let tx = self.dm_tx.clone();
        let closes = self.domain.dm_closes();
        self.aux.spawn(async move {
            let result = dms.decide_request(id, decision).await;
            // The accept's `dm_channel_open` may be missed or carry no last
            // line, so the DM list is read after it (like an opened DM).
            let dms = if result.is_ok() && decision == RequestDecision::Accept {
                Some(with_retries(|| dms.list()).await)
            } else {
                None
            };
            let done = RequestDecided {
                id,
                channel: channel.filter(|_| decision == RequestDecision::Accept),
                block: (decision == RequestDecision::Block).then_some(sender),
                closes,
                result,
                dms,
                reply,
            };
            let _ = tx.send(DmDone::RequestDecided(Box::new(done))).await;
        });
    }

    pub(super) fn finish_request_decided(&mut self, done: RequestDecided) {
        match done.block {
            // The server blocks before it marks the request, so the block
            // may stand after any failure.
            Some(Some(sender)) => {
                let took = done.result.is_ok();
                self.settle_block_write(sender, true, took, !took);
            }
            Some(None) => self.start_block_read(),
            None => {}
        }
        match done.result {
            Ok(()) => {
                // The server's 200 is the word: the request leaves at once,
                // so a read begun before cannot bring it back, and the frame
                // that follows changes nothing. An accepted request's DM
                // joins the list in the same group.
                let mut d = self.domain.apply_request_decided(done.id);
                let answer = match done.dms {
                    Some(Ok(list)) => {
                        d.extend(self.domain.apply_dm_list(&list.dm_channels, done.closes));
                        Ok(done.channel)
                    }
                    // The accept went through but the DM list could not be
                    // read. Its `dm_channel_open` may have brought the DM;
                    // if not, answer without one rather than name a DM the
                    // list does not hold (G-400).
                    Some(Err(e)) => {
                        tracing::warn!(error = %e, "no DM list after an accepted request");
                        Ok(done.channel.filter(|c| self.domain.is_open_dm(*c)))
                    }
                    None => Ok(done.channel),
                };
                self.emit(d);
                let _ = done.reply.send(answer);
            }
            Err(e) => {
                // Decided elsewhere, or gone: read the inbox instead of
                // guessing (a request disappearing proves nothing).
                if is_gone(&e) {
                    self.start_request_read();
                }
                let _ = done.reply.send(Err(e));
            }
        }
    }
}
