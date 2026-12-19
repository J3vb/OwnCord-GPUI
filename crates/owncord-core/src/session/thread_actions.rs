//! The session side of threads: create, update, delete and follow (see
//! [`crate::threads`]), the thread frames, and the thread list reads.

use std::sync::Arc;

use owncord_proto::payloads::{
    MessagePage, ThreadCreate, ThreadDelete, ThreadFollow, ThreadInfo, ThreadPage, ThreadUpdate,
};
use owncord_proto::{ChannelId, RequestId};
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::msg_actions::ActResult;
use super::{Live, Task, write};
use crate::actions::{ActionOutcome, Waits};
use crate::error::ApiError;
use crate::history::ThreadQuery;
use crate::threads::{ThreadAction, auto_archive_is_valid, thread_name_is_valid};

/// The answer to a thread list read: the page as read.
pub type ThreadsReply = oneshot::Sender<Result<ThreadPage, ApiError>>;

impl Task {
    pub(super) fn thread_act(
        &mut self,
        live: Option<&Live>,
        request: RequestId,
        action: ThreadAction,
        reply: oneshot::Sender<ActionOutcome>,
    ) {
        let Some(live) = live.filter(|_| self.actions.has_room()) else {
            let _ = reply.send(ActionOutcome::NotSent);
            return;
        };
        let waits = match action {
            ThreadAction::Create {
                channel,
                message,
                name,
                auto_archive_minutes,
            } => {
                if !thread_name_is_valid(&name) || !auto_archive_is_valid(auto_archive_minutes) {
                    let _ = reply.send(ActionOutcome::NotSent);
                    return;
                }
                let frame = ThreadCreate {
                    channel_id: channel,
                    message_id: message,
                    name: name.trim().to_owned(),
                    auto_archive_minutes,
                };
                write(live, Some(request), &frame).then_some(Waits::ThreadCreate)
            }
            ThreadAction::Update {
                thread,
                name,
                archived,
                locked,
                auto_archive_minutes,
            } => {
                let bad_name = name.as_deref().is_some_and(|n| !thread_name_is_valid(n));
                if bad_name || !auto_archive_is_valid(auto_archive_minutes) {
                    let _ = reply.send(ActionOutcome::NotSent);
                    return;
                }
                let frame = ThreadUpdate {
                    name: name.map(|n| n.trim().to_owned()),
                    archived,
                    locked,
                    auto_archive_minutes,
                    ..ThreadUpdate::new(thread)
                };
                write(live, Some(request), &frame).then_some(Waits::ThreadReply)
            }
            ThreadAction::Delete { thread } => {
                let frame = ThreadDelete { thread_id: thread };
                write(live, Some(request), &frame).then_some(Waits::ThreadDelete(thread))
            }
            ThreadAction::Follow { thread, follow } => {
                let frame = ThreadFollow {
                    thread_id: thread,
                    follow,
                };
                write(live, Some(request), &frame).then_some(Waits::ThreadReply)
            }
        };
        match waits {
            Some(w) => self.actions.add(request, w, Instant::now(), reply),
            None => {
                let _ = reply.send(ActionOutcome::NotSent);
            }
        }
    }

    /// A thread create was refused because the message already has a
    /// thread: that thread is read, so the caller finds it on the starter.
    pub(super) fn thread_exists(&mut self, thread: ChannelId) {
        let Ok(permit) = Arc::clone(&self.action_calls).try_acquire_owned() else {
            return;
        };
        let history = Arc::clone(&self.history);
        let tx = self.act_tx.clone();
        let since = self.domain.thread_mark();
        self.aux.spawn(async move {
            let result = history.thread(thread).await;
            drop(permit);
            if let Ok(info) = result {
                let info = Box::new(info);
                let _ = tx.send(ActResult::Thread { info, since }).await;
            }
        });
    }

    /// Reads a page of `channel`'s threads; they join the known set.
    pub(super) fn load_threads(
        &mut self,
        channel: ChannelId,
        query: ThreadQuery,
        reply: ThreadsReply,
    ) {
        let Ok(permit) = Arc::clone(&self.action_calls).try_acquire_owned() else {
            let _ = reply.send(Err(ApiError::Transport(
                owncord_transport::TransportError::Closed,
            )));
            return;
        };
        let history = Arc::clone(&self.history);
        let tx = self.act_tx.clone();
        let since = self.domain.thread_mark();
        self.aux.spawn(async move {
            let result = history.threads(channel, query).await;
            drop(permit);
            let _ = tx
                .send(ActResult::Threads {
                    result,
                    reply,
                    since,
                })
                .await;
        });
    }

    /// A thread read in the background: it joins the known set.
    pub(super) fn on_thread_read(&mut self, info: &ThreadInfo, since: u64) {
        let d = self.domain.apply_thread_read(info, since);
        self.emit(d);
    }

    /// A thread list page arrived.
    pub(super) fn on_threads_read(
        &mut self,
        result: Result<ThreadPage, ApiError>,
        reply: ThreadsReply,
        since: u64,
    ) {
        if let Ok(page) = &result {
            let d = self.domain.learn_threads(page.threads.iter(), since);
            self.emit(d);
        }
        let _ = reply.send(result);
    }

    /// The threads on the starter messages of a history page.
    pub(super) fn learn_page_threads(&mut self, page: &MessagePage, since: u64) {
        let d = self.domain.learn_threads(
            page.messages.iter().filter_map(|m| m.thread.as_ref()),
            since,
        );
        self.emit(d);
    }
}
