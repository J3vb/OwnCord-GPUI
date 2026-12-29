//! Threads in the domain state: the set ([`Threads`]) and the link
//! from a starter message's row to its thread.

use owncord_proto::payloads::{
    ChannelKind, ChatMessage, ReadyThread, ThreadDeleted, ThreadFollowUpdate, ThreadInfo,
    ThreadPage,
};

use super::DomainState;
use crate::delta::{DeltaKind, WindowKey};
use crate::history::ThreadQuery;
use owncord_proto::{ChannelId, MessageId};

mod known;
pub use known::Threads;

impl DomainState {
    /// The threads the session knows.
    pub fn threads(&self) -> &Threads {
        &self.threads
    }

    /// The live-change count of the threads now; a REST read that learns
    /// threads notes it when it starts.
    pub fn thread_mark(&self) -> u64 {
        self.threads.mark()
    }

    /// Threads a REST read returned (history pages or a list) that started
    /// at `since` ([`DomainState::thread_mark`]).
    pub fn learn_threads<'a>(
        &mut self,
        list: impl IntoIterator<Item = &'a ThreadInfo>,
        since: u64,
    ) -> Vec<DeltaKind> {
        let list: Vec<&ThreadInfo> = list.into_iter().collect();
        let mut out: Vec<DeltaKind> = (list.iter().copied())
            .flat_map(|t| self.end_replaced(t))
            .collect();
        out.extend(self.threads.learn_read(list, since));
        out
    }

    /// `t` hangs on a message that had an earlier thread: that one is gone,
    /// which nobody told while its channel was not on screen.
    fn end_replaced(&mut self, t: &ThreadInfo) -> Vec<DeltaKind> {
        let before = (t.starter_message_id).and_then(|m| self.threads.of_starter(m));
        let Some(old) = before.filter(|old| old.id < t.id) else {
            return Vec::new();
        };
        self.apply_thread_deleted(&ThreadDeleted {
            thread_id: old.id,
            channel_id: old.parent,
        })
    }

    /// A page read started at `since` lists these messages. A known thread
    /// hung on one the server lists without a thread was deleted while
    /// nothing was listening.
    pub fn forget_threads(&mut self, messages: &[ChatMessage], since: u64) -> Vec<DeltaKind> {
        let gone: Vec<ThreadDeleted> = messages
            .iter()
            .filter(|m| m.thread.is_none() && m.kind.is_none())
            .filter_map(|m| self.threads.of_starter(m.id))
            .filter(|t| !self.threads.changed_since(t.id, since))
            .map(|t| ThreadDeleted {
                thread_id: t.id,
                channel_id: t.parent,
            })
            .collect();
        let mut out = Vec::new();
        for d in &gone {
            let dropped = self.threads.forget(d.thread_id);
            out.extend(self.drop_thread(d, dropped));
        }
        out
    }

    /// A page of `parent`'s post list, read from `since` on. Also answers
    /// whether it should name `open`, the thread on screen, and does not:
    /// what became of that one has to be read.
    pub fn learn_posts(
        &mut self,
        parent: ChannelId,
        query: &ThreadQuery,
        page: &ThreadPage,
        since: u64,
        open: Option<ChannelId>,
    ) -> (Vec<DeltaKind>, bool) {
        let forum = (self.channel_row(parent)).is_some_and(|c| c.kind == ChannelKind::Forum);
        let (mut out, missing) = if forum {
            (self.threads).drop_missing(parent, query, page, since, open)
        } else {
            (Vec::new(), false)
        };
        out.extend(self.learn_threads(page.threads.iter(), since));
        (out, missing)
    }

    /// The server does not have thread `id` any more.
    pub fn thread_not_found(&mut self, id: ChannelId) -> Vec<DeltaKind> {
        let Some(row) = self.threads.get(id) else {
            return Vec::new();
        };
        self.apply_thread_deleted(&ThreadDeleted {
            thread_id: id,
            channel_id: row.parent,
        })
    }

    /// Whether `id` is a forum post whose tags and opening message are not
    /// known: `ready.threads` leaves them out.
    pub fn lacks_post_data(&self, id: ChannelId) -> bool {
        (self.threads.get(id)).is_some_and(|t| {
            t.post.is_none()
                && (self.channel_row(t.parent)).is_some_and(|c| c.kind == ChannelKind::Forum)
        })
    }

    /// One thread read over REST (started at `since`); its starter row
    /// shows it.
    pub fn apply_thread_read(&mut self, t: &ThreadInfo, since: u64) -> Vec<DeltaKind> {
        let mut out = self.end_replaced(t);
        out.extend(self.threads.learn_read([t], since));
        out.extend(self.link_starter(t));
        out
    }

    /// `thread_changed`: the thread's state, and its starter row shows it.
    pub fn apply_thread_changed(&mut self, t: &ThreadInfo) -> Vec<DeltaKind> {
        let mut out = self.end_replaced(t);
        out.extend(self.threads.learn([t]));
        out.extend(self.link_starter(t));
        out
    }

    /// `thread_create_ok`: the viewer's new thread.
    pub fn apply_thread_created(&mut self, t: &ThreadInfo) -> Vec<DeltaKind> {
        let mut out = self.end_replaced(t);
        out.extend(self.threads.created(t));
        out.extend(self.follow_counts(t.id, true));
        out.extend(self.link_starter(t));
        out
    }

    /// `ready.threads` (a full `ready` only).
    pub fn apply_ready_threads(&mut self, followed: Option<&[ReadyThread]>) -> Vec<DeltaKind> {
        let mut out = self
            .threads
            .apply_ready(followed.map(|l| l.iter().map(|t| &t.thread)));
        out.extend(self.read.ready_threads(followed.unwrap_or_default()));
        out.extend(self.read_sync());
        out
    }

    /// `thread_follow_update`.
    pub fn apply_thread_follow(&mut self, u: &ThreadFollowUpdate) -> Vec<DeltaKind> {
        if !u.following {
            self.gone.unfollow(u.thread_id);
        }
        let new = u.thread.as_ref().filter(|_| u.following);
        let mut out = new.map_or_else(Vec::new, |t| self.end_replaced(t));
        out.extend(self.threads.apply_follow(u));
        out.extend(self.follow_counts(u.thread_id, false));
        out
    }

    /// `thread_follow_ok`.
    pub fn apply_thread_following(&mut self, id: ChannelId, following: bool) -> Vec<DeltaKind> {
        let mut out = self.threads.set_following(id, following);
        out.extend(self.follow_counts(id, true));
        out
    }

    /// Counters exist for the threads the viewer follows, and no others.
    /// `by_hand`: see [`ReadTracker::follow`](super::ReadTracker::follow).
    fn follow_counts(&mut self, id: ChannelId, by_hand: bool) -> Vec<DeltaKind> {
        let followed = (self.threads.get(id)).is_some_and(|t| t.following == Some(true));
        if !followed {
            return self.read.unfollow(id).into_iter().collect();
        }
        let mut out: Vec<DeltaKind> = self.read.follow(id, by_hand).into_iter().collect();
        out.extend(self.read_sync());
        out
    }

    /// `thread_deleted`: gone, and its starter row loses the link (the
    /// message may start a new one).
    pub fn apply_thread_deleted(&mut self, d: &ThreadDeleted) -> Vec<DeltaKind> {
        self.gone.unfollow(d.thread_id);
        let dropped = self.threads.delete(d.thread_id);
        self.drop_thread(d, dropped)
    }

    fn drop_thread(
        &mut self,
        d: &ThreadDeleted,
        (starter, mut out): (Option<MessageId>, Vec<DeltaKind>),
    ) -> Vec<DeltaKind> {
        out.extend(self.read.unfollow(d.thread_id));
        if let Some(m) = starter {
            out.extend(self.set_row_thread(d.channel_id, m, d.thread_id, false));
        }
        out
    }

    fn link_starter(&mut self, t: &ThreadInfo) -> Vec<DeltaKind> {
        match t.starter_message_id {
            Some(m) if !self.threads.is_deleted(t.id) => {
                self.set_row_thread(t.parent_id, m, t.id, true)
            }
            _ => Vec::new(),
        }
    }

    fn set_row_thread(
        &mut self,
        parent: ChannelId,
        message: MessageId,
        thread: ChannelId,
        linked: bool,
    ) -> Vec<DeltaKind> {
        let w = WindowKey(parent);
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        let row = win.change_row(message, |row| {
            let next = if linked {
                Some(thread)
            } else {
                row.thread.filter(|t| *t != thread)
            };
            let changed = row.thread != next;
            row.thread = next;
            changed
        });
        row.map(|row| DeltaKind::MessageReplaced { window: w, row })
            .into_iter()
            .collect()
    }
}
