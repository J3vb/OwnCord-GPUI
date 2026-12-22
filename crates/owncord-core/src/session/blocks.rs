//! The block list in the session (D-174): the read at every connection, and
//! the block and unblock calls.

use std::sync::Arc;

use owncord_proto::UserId;
use tokio::sync::oneshot;

use super::server_frames::with_retries;
use super::{DmDone, Task};
use crate::blocks::BlockRead;
use crate::error::ApiError;
use crate::privacy_api::{PrivacyCall, PrivacyReply};

/// Where a privacy call's answer goes.
pub(super) type PrivacyAnswer = oneshot::Sender<Result<PrivacyReply, ApiError>>;

/// A block list read finished.
pub(super) struct BlocksRead {
    read: BlockRead,
    list: Result<Vec<UserId>, ApiError>,
    /// Who asked for the list; `None` for the session's own reads.
    reply: Option<PrivacyAnswer>,
}

/// A block or unblock was answered.
pub(super) struct BlockWritten {
    user: UserId,
    blocked: bool,
    result: Result<(), ApiError>,
    reply: PrivacyAnswer,
}

impl Task {
    /// Reads the block list for the session itself. The server sends no
    /// event when it changes, so this runs at every connection; a read that
    /// fails keeps the list as it was.
    pub(super) fn start_block_read(&mut self) {
        let read = self.domain.begin_block_read();
        let source = Arc::clone(&self.privacy_source);
        let tx = self.dm_tx.clone();
        self.aux.spawn(async move {
            let list = with_retries(|| source.list_blocks()).await;
            let reply = None;
            let done = BlocksRead { read, list, reply };
            let _ = tx.send(DmDone::BlocksRead(Box::new(done))).await;
        });
    }

    /// Runs a privacy call. Those about blocks also move the session's own
    /// list; the answer goes out after it did.
    pub(super) fn start_privacy(&mut self, call: PrivacyCall, reply: PrivacyAnswer) {
        let source = Arc::clone(&self.privacy_source);
        let (user, blocked) = match call {
            PrivacyCall::Block(user) => (user, true),
            PrivacyCall::Unblock(user) => (user, false),
            PrivacyCall::ListBlocks => {
                let read = self.domain.begin_block_read();
                let tx = self.dm_tx.clone();
                self.aux.spawn(async move {
                    let list = source.list_blocks().await;
                    let reply = Some(reply);
                    let done = BlocksRead { read, list, reply };
                    let _ = tx.send(DmDone::BlocksRead(Box::new(done))).await;
                });
                return;
            }
            PrivacyCall::GetDmPrivacy | PrivacyCall::SetDmPrivacy(_) => {
                self.aux.spawn(async move {
                    let _ = reply.send(call.run(source.as_ref()).await);
                });
                return;
            }
        };
        self.domain.begin_block_write(user);
        let tx = self.dm_tx.clone();
        self.aux.spawn(async move {
            let done = BlockWritten {
                user,
                blocked,
                result: call.run(source.as_ref()).await.map(drop),
                reply,
            };
            let _ = tx.send(DmDone::BlockWritten(Box::new(done))).await;
        });
    }

    pub(super) fn finish_block_read(&mut self, done: BlocksRead) {
        match &done.list {
            Ok(list) => {
                let d = self.domain.apply_block_list(done.read, list);
                self.emit(d);
            }
            Err(e) => tracing::debug!(error = %e, "the block list was not read"),
        }
        if let Some(reply) = done.reply {
            let _ = reply.send(done.list.map(PrivacyReply::Blocks));
        }
    }

    pub(super) fn finish_block_written(&mut self, done: BlockWritten) {
        // A call whose answer was lost may still have been taken.
        let unsure = |e: &ApiError| !matches!(e.status(), Some(400..=499));
        let unsure = done.result.as_ref().is_err_and(unsure);
        self.settle_block_write(done.user, done.blocked, done.result.is_ok(), unsure);
        let _ = done.reply.send(done.result.map(|()| PrivacyReply::Done));
    }

    /// A call that blocks or unblocks `user`, begun with `begin_block_write`,
    /// was answered: moves the list when the server `took` it, and reads the
    /// list again when the outcome is `unsure` or several calls were out at
    /// once (the server may have taken them in either order).
    pub(super) fn settle_block_write(
        &mut self,
        user: UserId,
        blocked: bool,
        took: bool,
        unsure: bool,
    ) {
        let overlapped = self.domain.end_block_write(user);
        if took {
            let d = self.domain.apply_block(user, blocked);
            self.emit(d);
        }
        if overlapped || unsure {
            self.start_block_read();
        }
    }
}
