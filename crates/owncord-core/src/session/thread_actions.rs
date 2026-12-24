//! The session side of threads: create, update, delete and follow (see
//! [`crate::threads`]), the thread frames, and the thread list reads.

use super::msg_actions::slot;
use std::sync::Arc;

use owncord_proto::payloads::{
    ChatMessage, MAX_POST_TAGS, ThreadCreate, ThreadDelete, ThreadFollow, ThreadInfo, ThreadPage,
    ThreadUpdate,
};
use owncord_proto::{ChannelId, RequestId};
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::msg_actions::ActResult;
use super::{Live, Task, write};
use crate::actions::{ActionOutcome, Waits};
use crate::delta::JumpLanding;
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
                tags,
            } => {
                let bad_tags = tags.as_ref().is_some_and(|t| t.len() > MAX_POST_TAGS);
                let bad_name = name.as_deref().is_some_and(|n| !thread_name_is_valid(n));
                if bad_name || bad_tags || !auto_archive_is_valid(auto_archive_minutes) {
                    let _ = reply.send(ActionOutcome::NotSent);
                    return;
                }
                let frame = ThreadUpdate {
                    name: name.map(|n| n.trim().to_owned()),
                    archived,
                    locked,
                    auto_archive_minutes,
                    tag_ids: tags,
                    ..ThreadUpdate::new(thread)
                };
                write(live, Some(request), &frame).then_some(Waits::Reply)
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
                write(live, Some(request), &frame).then_some(Waits::Reply)
            }
        };
        match waits {
            Some(w) => self.actions.add(request, w, Instant::now(), reply),
            None => {
                let _ = reply.send(ActionOutcome::NotSent);
            }
        }
    }

    /// Reads `thread` alone, so it joins the known set: a search hit may be
    /// in one the session does not know, and a create is refused when the
    /// message already has one (the caller finds it on the starter).
    pub(super) fn read_thread(
        &mut self,
        thread: ChannelId,
        reply: Option<oneshot::Sender<JumpLanding>>,
    ) {
        let calls = Arc::clone(&self.read_calls);
        let history = Arc::clone(&self.history);
        let tx = self.act_tx.clone();
        let since = self.domain.thread_mark();
        self.aux.spawn(async move {
            let Some(permit) = slot(calls).await else {
                if let Some(reply) = reply {
                    let _ = reply.send(JumpLanding::Failed);
                }
                return;
            };
            let result = history.thread(thread).await;
            drop(permit);
            let _ = tx
                .send(ActResult::Thread {
                    id: thread,
                    result: result.map(Box::new),
                    since,
                    reply,
                })
                .await;
        });
    }

    /// Reads a page of `channel`'s threads; they join the known set.
    pub(super) fn load_threads(
        &mut self,
        channel: ChannelId,
        query: ThreadQuery,
        reply: ThreadsReply,
    ) {
        let calls = Arc::clone(&self.read_calls);
        let history = Arc::clone(&self.history);
        let tx = self.act_tx.clone();
        let since = self.domain.thread_mark();
        self.aux.spawn(async move {
            let Some(permit) = slot(calls).await else {
                let _ = reply.send(Err(ApiError::Transport(
                    owncord_transport::TransportError::Closed,
                )));
                return;
            };
            let result = history.threads(channel, query.clone()).await;
            drop(permit);
            let _ = tx
                .send(ActResult::Threads {
                    channel,
                    query,
                    result,
                    reply,
                    since,
                })
                .await;
        });
    }

    /// A thread read in the background: it joins the known set.
    pub(super) fn on_thread_read(
        &mut self,
        id: ChannelId,
        result: Result<Box<ThreadInfo>, ApiError>,
        since: u64,
        reply: Option<oneshot::Sender<JumpLanding>>,
    ) {
        let landing = match result {
            Ok(info) => {
                let d = self.domain.apply_thread_read(&info, since);
                self.emit(d);
                // Not learned: it was deleted while the read ran.
                match self.domain.threads().get(id) {
                    Some(_) => JumpLanding::Found,
                    None => JumpLanding::Gone,
                }
            }
            Err(e) if e.status() == Some(404) => {
                let d = self.domain.thread_not_found(id);
                self.emit(d);
                JumpLanding::Gone
            }
            Err(_) => JumpLanding::Failed,
        };
        if let Some(reply) = reply {
            let _ = reply.send(landing);
        }
    }

    /// A thread list page arrived.
    pub(super) fn on_threads_read(
        &mut self,
        channel: ChannelId,
        query: &ThreadQuery,
        result: Result<ThreadPage, ApiError>,
        reply: ThreadsReply,
        since: u64,
    ) {
        if let Ok(page) = &result {
            let open = self.subs.panes().thread;
            let (d, missing) = self.domain.learn_posts(channel, query, page, since, open);
            self.emit(d);
            // Archived or deleted while nothing was listening: its own read
            // says which.
            if let Some(open) = open.filter(|_| missing) {
                self.read_thread(open, None);
            }
        }
        let _ = reply.send(result);
    }

    /// The threads on the starter messages of a history page.
    pub(super) fn learn_page_threads(&mut self, messages: &[ChatMessage], since: u64) {
        let mut d = self.domain.forget_threads(messages, since);
        d.extend(
            self.domain
                .learn_threads(messages.iter().filter_map(|m| m.thread.as_ref()), since),
        );
        self.emit(d);
    }
}
