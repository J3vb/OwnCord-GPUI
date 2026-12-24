//! What the viewer asks of a thread, and what its name and archive time may be.

use crate::delta::JumpLanding;
use crate::error::ApiError;
use crate::history::ThreadQuery;
use crate::session::actions::{ActResult, slot};
use crate::session::{ActionOutcome, Live, Task, Waits, write};
use owncord_proto::payloads::{
    ChatMessage, MAX_POST_TAGS, ThreadCreate, ThreadDelete, ThreadFollow, ThreadInfo, ThreadPage,
    ThreadUpdate,
};
use owncord_proto::{ChannelId, MessageId, RequestId, TagId};
use std::fmt;
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio::time::Instant;

/// What the user asked to do to a thread.
#[derive(Clone, PartialEq, Eq)]
pub enum ThreadAction {
    /// Start a thread on `message` of text channel `channel`.
    Create {
        /// The parent.
        channel: ChannelId,
        /// The starter message.
        message: MessageId,
        /// 1 to 100 characters.
        name: String,
        /// One of `AUTO_ARCHIVE_MINUTES`; `None` for the default (a day).
        auto_archive_minutes: Option<u32>,
    },
    /// Change a thread (an absent field is unchanged).
    Update {
        /// The thread.
        thread: ChannelId,
        /// A new name.
        name: Option<String>,
        /// Archive or unarchive.
        archived: Option<bool>,
        /// Lock or unlock (moderators).
        locked: Option<bool>,
        /// A new idle period.
        auto_archive_minutes: Option<u32>,
        /// A forum post's tags, all of them (at most 5).
        tags: Option<Vec<TagId>>,
    },
    /// Delete a thread and its messages (moderators).
    Delete {
        /// The thread.
        thread: ChannelId,
    },
    /// Follow or unfollow a thread.
    Follow {
        /// The thread.
        thread: ChannelId,
        /// Follow (`true`) or unfollow.
        follow: bool,
    },
}

impl fmt::Debug for ThreadAction {
    /// Never the name (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Create {
                channel, message, ..
            } => f
                .debug_struct("Create")
                .field("channel", channel)
                .field("message", message)
                .finish_non_exhaustive(),
            Self::Update {
                thread,
                archived,
                locked,
                ..
            } => f
                .debug_struct("Update")
                .field("thread", thread)
                .field("archived", archived)
                .field("locked", locked)
                .finish_non_exhaustive(),
            Self::Delete { thread } => f.debug_struct("Delete").field("thread", thread).finish(),
            Self::Follow { thread, follow } => f
                .debug_struct("Follow")
                .field("thread", thread)
                .field("follow", follow)
                .finish(),
        }
    }
}

/// Whether `name` is a thread name the server would take: 1 to 100
/// characters once trimmed, on one line.
pub fn thread_name_is_valid(name: &str) -> bool {
    let t = name.trim();
    !t.is_empty()
        && t.chars().count() <= owncord_proto::payloads::MAX_THREAD_NAME_CHARS
        && !t.chars().any(char::is_control)
}

/// Whether `minutes` is an idle period the server takes.
pub fn auto_archive_is_valid(minutes: Option<u32>) -> bool {
    minutes.is_none_or(|m| owncord_proto::payloads::AUTO_ARCHIVE_MINUTES.contains(&m))
}

/// The answer to a thread list read: the page as read.
pub type ThreadsReply = oneshot::Sender<Result<ThreadPage, ApiError>>;

impl Task {
    pub(in crate::session) fn thread_act(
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
    pub(in crate::session) fn read_thread(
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
    pub(in crate::session) fn load_threads(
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
    pub(in crate::session) fn on_thread_read(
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
    pub(in crate::session) fn on_threads_read(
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
    pub(in crate::session) fn learn_page_threads(&mut self, messages: &[ChatMessage], since: u64) {
        let mut d = self.domain.forget_threads(messages, since);
        d.extend(
            self.domain
                .learn_threads(messages.iter().filter_map(|m| m.thread.as_ref()), since),
        );
        self.emit(d);
    }
}
