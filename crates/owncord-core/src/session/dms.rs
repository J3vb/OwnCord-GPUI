//! The DM routes: opening, group changes, reading the list again, and their results.

use crate::session::{FETCH_RETRY_DELAYS, Task, age_gate, blocks, dm_requests};
use owncord_proto::{ChannelId, UserId};
use std::sync::Arc;
use tokio::sync::oneshot;

/// One group DM route with its arguments (api.md "Group DMs").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupDmOp {
    /// `POST /dms/group`.
    Create {
        /// 2 to 9 other users.
        recipients: Vec<UserId>,
        /// The name, or `""`.
        name: String,
    },
    /// `PATCH /dms/{id}`.
    Rename {
        /// The group.
        channel: ChannelId,
        /// The new name; `""` clears it.
        name: String,
    },
    /// `POST /dms/{id}/members`.
    AddMembers {
        /// The group.
        channel: ChannelId,
        /// 1 to 9 users.
        users: Vec<UserId>,
    },
    /// `DELETE /dms/{id}/members/{user}` (owner only).
    RemoveMember {
        /// The group.
        channel: ChannelId,
        /// The member to remove.
        user: UserId,
    },
    /// `PUT /dms/{id}/owner` (owner only).
    TransferOwner {
        /// The group.
        channel: ChannelId,
        /// The new owner, a member.
        user: UserId,
    },
    /// `DELETE /dms/{id}/icon`.
    RemoveIcon {
        /// The group.
        channel: ChannelId,
    },
}

/// What a DM task delivers to the session.
pub(in crate::session) enum DmDone {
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
    CategoriesRead(Result<Vec<owncord_proto::payloads::WireCategory>, crate::error::ApiError>),
}

/// A group DM route answered.
pub(in crate::session) struct GroupDone {
    pub(in crate::session) channel: ChannelId,
    /// The close and `dm_channel_open` counts when the route was called.
    pub(in crate::session) marks: crate::state::DmMarks,
    /// The summary the route answered with; `None` for a `204`.
    pub(in crate::session) summary: Option<owncord_proto::payloads::DmSummary>,
    pub(in crate::session) reply: oneshot::Sender<Result<ChannelId, crate::error::ApiError>>,
}

/// A DM opened over REST and the list read after it.
pub(in crate::session) struct DmOpened {
    pub(in crate::session) channel: ChannelId,
    /// The DM close count when the list was asked for.
    pub(in crate::session) closes: u64,
    pub(in crate::session) list: Result<owncord_proto::payloads::DmList, crate::error::ApiError>,
    pub(in crate::session) reply: oneshot::Sender<Result<ChannelId, crate::error::ApiError>>,
}

impl Task {
    /// Reads the DM list again when a delete left a row without its last
    /// line, one read at a time.
    pub(in crate::session) fn reread_dms(&mut self) {
        if self.rereading_dms || !self.domain.take_dm_list_stale() {
            return;
        }
        self.rereading_dms = true;
        let dms = Arc::clone(&self.dms);
        let tx = self.dm_tx.clone();
        let closes = self.domain.dm_closes();
        self.aux.spawn(async move {
            let mut list = dms.list().await;
            for delay in FETCH_RETRY_DELAYS {
                if !list.as_ref().is_err_and(|e| e.is_retryable()) {
                    break;
                }
                tokio::time::sleep(delay).await;
                list = dms.list().await;
            }
            let _ = tx.send(DmDone::Reread(list, closes)).await;
        });
    }

    pub(in crate::session) fn start_open_dm(
        &mut self,
        user: UserId,
        reply: oneshot::Sender<Result<ChannelId, crate::error::ApiError>>,
    ) {
        let dms = Arc::clone(&self.dms);
        let tx = self.dm_tx.clone();
        let closes = self.domain.dm_closes();
        self.aux.spawn(async move {
            let channel = match dms.open(user).await {
                Ok(r) => r.channel_id,
                Err(e) => {
                    let _ = reply.send(Err(e));
                    return;
                }
            };
            // The list is read after the open, so it holds the DM. The open
            // sends the caller no frame (G-400), so a read that still fails
            // after the retries answers with its error: the DM would
            // otherwise stay missing until the next `ready`.
            let mut list = dms.list().await;
            for delay in FETCH_RETRY_DELAYS {
                if !list.as_ref().is_err_and(|e| e.is_retryable()) {
                    break;
                }
                tokio::time::sleep(delay).await;
                list = dms.list().await;
            }
            // A separate task may wait for room; the session never does.
            let _ = tx
                .send(DmDone::Opened(DmOpened {
                    channel,
                    list,
                    closes,
                    reply,
                }))
                .await;
        });
    }

    pub(in crate::session) fn start_group_dm(
        &mut self,
        op: GroupDmOp,
        reply: oneshot::Sender<Result<ChannelId, crate::error::ApiError>>,
    ) {
        let dms = Arc::clone(&self.dms);
        let tx = self.dm_tx.clone();
        let marks = self.domain.dm_marks();
        self.aux.spawn(async move {
            let done = match op {
                GroupDmOp::Create { recipients, name } => dms
                    .create_group(recipients, name)
                    .await
                    .map(|s| (s.channel_id, Some(s))),
                GroupDmOp::Rename { channel, name } => {
                    dms.rename_group(channel, name).await.map(|s| (channel, s))
                }
                GroupDmOp::AddMembers { channel, users } => {
                    dms.add_members(channel, users).await.map(|s| (channel, s))
                }
                GroupDmOp::RemoveMember { channel, user } => dms
                    .remove_member(channel, user)
                    .await
                    .map(|()| (channel, None)),
                GroupDmOp::TransferOwner { channel, user } => dms
                    .transfer_owner(channel, user)
                    .await
                    .map(|s| (channel, s)),
                GroupDmOp::RemoveIcon { channel } => {
                    dms.remove_icon(channel).await.map(|s| (channel, s))
                }
            };
            match done {
                Ok((channel, summary)) => {
                    // A separate task may wait for room; the session never does.
                    let _ = tx
                        .send(DmDone::Group(Box::new(GroupDone {
                            channel,
                            marks,
                            summary,
                            reply,
                        })))
                        .await;
                }
                Err(e) => {
                    let _ = reply.send(Err(e));
                }
            }
        });
    }

    pub(in crate::session) fn finish_dm(&mut self, done: DmDone) {
        match done {
            DmDone::Opened(opened) => self.finish_open_dm(opened),
            DmDone::Reread(list, closes) => {
                self.rereading_dms = false;
                match list {
                    Ok(list) => {
                        let d = self.domain.apply_dm_reread(&list.dm_channels, closes);
                        self.emit(d);
                    }
                    Err(e) => tracing::debug!(error = %e, "the DM list was not read again"),
                }
                self.reread_dms();
            }
            DmDone::RequestRead(r) => self.finish_request_read(*r),
            DmDone::RequestDecided(r) => self.finish_request_decided(*r),
            DmDone::BlocksRead(r) => self.finish_block_read(*r),
            DmDone::BlockWritten(w) => self.finish_block_written(*w),
            DmDone::ConsentWritten(w) => self.finish_age_consent(*w),
            DmDone::CategoriesRead(list) => self.finish_categories(list),
            DmDone::Group(g) => {
                if let Some(summary) = &g.summary {
                    let d = self.domain.apply_dm_reply(summary, g.marks);
                    self.emit(d);
                }
                let _ = g.reply.send(Ok(g.channel));
            }
        }
    }

    pub(in crate::session) fn finish_open_dm(&mut self, opened: DmOpened) {
        match opened.list {
            Ok(list) => {
                let d = self.domain.apply_dm_list(&list.dm_channels, opened.closes);
                self.emit(d);
                self.reread_dms();
                let _ = opened.reply.send(Ok(opened.channel));
            }
            Err(e) => {
                let _ = opened.reply.send(Err(e));
            }
        }
    }
}
