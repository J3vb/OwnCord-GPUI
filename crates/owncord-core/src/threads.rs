//! Threads the session knows (protocol.md "Threads"): from a starter
//! message's `thread`, `thread_changed`, `thread_create_ok`, the viewer's
//! follows (`ready.threads`, `thread_follow_update`) and the list route.
//!
//! The set is a whole value: each change is one `DeltaKind::ThreadsChanged`
//! (last write wins in the accumulator). A thread deleted while a frame
//! about it was in flight stays deleted: a `thread_changed` read just
//! before the delete may arrive after it.

mod walk;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;
use std::sync::Arc;

use owncord_proto::payloads::{ThreadFollowUpdate, ThreadInfo};
use owncord_proto::{ChannelId, MessageId, TagId, UserId};

use crate::delta::DeltaKind;
use crate::forums::PostRow;
use crate::rows::clean_name;
use walk::Walk;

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

/// Deleted thread ids remembered against late frames.
const RECENT_DELETES: usize = 256;

/// One thread.
#[derive(Clone, PartialEq, Eq)]
pub struct ThreadRow {
    /// The thread (a channel id; its messages are a window of that id).
    pub id: ChannelId,
    /// The channel it belongs to.
    pub parent: ChannelId,
    /// Its name.
    pub name: Arc<str>,
    /// Who started it, while known.
    pub owner: Option<UserId>,
    /// The message it was started on (none for a forum post).
    pub starter: Option<MessageId>,
    /// Read-only until unarchived.
    pub archived: bool,
    /// Locked by a moderator.
    pub locked: bool,
    /// Idle minutes before it archives itself.
    pub auto_archive_minutes: u32,
    /// User messages in it.
    pub message_count: u32,
    /// The latest reply (RFC 3339), if any.
    pub last_message_at: Option<Arc<str>>,
    /// When it was started (RFC 3339).
    pub created_at: Arc<str>,
    /// The viewer follows it; `None` while unknown (the server did not say).
    pub following: Option<bool>,
    /// A forum post's tags and opening message; `None` on any other thread.
    pub post: Option<Arc<PostRow>>,
}

/// What the viewer may change about a thread. A thread has no verdicts of
/// its own: a moderator is whoever may delete others' messages in its
/// parent channel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ThreadRights {
    /// Rename, archive and unarchive: a moderator, or whoever started it
    /// while it is not locked.
    pub manage: bool,
    /// Lock, unlock and delete, and write while it is locked.
    pub moderate: bool,
}

impl ThreadRow {
    /// What `me` may change about it, with its `parent` channel as the
    /// viewer sees it.
    pub fn rights(&self, parent: Option<&crate::ChannelRow>, me: Option<UserId>) -> ThreadRights {
        let moderate = parent.is_some_and(|c| c.can_delete_others == Some(true));
        ThreadRights {
            manage: moderate || (!self.locked && me.is_some() && self.owner == me),
            moderate,
        }
    }

    /// Whether the viewer may write in it: a locked one is for moderators.
    pub fn may_write(&self, rights: ThreadRights) -> bool {
        !self.locked || rights.moderate
    }
}

impl fmt::Debug for ThreadRow {
    /// Ids and flags only, never the name (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadRow")
            .field("id", &self.id)
            .field("parent", &self.parent)
            .field("starter", &self.starter)
            .field("archived", &self.archived)
            .field("locked", &self.locked)
            .field("message_count", &self.message_count)
            .field("following", &self.following)
            .finish_non_exhaustive()
    }
}

impl ThreadRow {
    /// A row from the wire, with `following` as known.
    pub fn from_wire(t: &ThreadInfo, following: Option<bool>) -> Self {
        Self {
            id: t.id,
            parent: t.parent_id,
            name: clean_name(&t.name),
            owner: t.owner_id,
            starter: t.starter_message_id,
            archived: t.archived,
            locked: t.locked,
            auto_archive_minutes: t.auto_archive_minutes,
            message_count: t.message_count,
            last_message_at: t.last_message_at.as_ref().map(|s| Arc::from(s.0.as_str())),
            created_at: Arc::from(t.created_at.0.as_str()),
            following,
            post: t.post.as_ref().map(|p| Arc::new(PostRow::from_wire(p))),
        }
    }

    /// Its replies: every message, but not a forum post's opening one.
    pub fn replies(&self) -> u32 {
        let opening = u32::from(self.post.is_some());
        self.message_count.saturating_sub(opening)
    }
}

/// The threads of one session.
#[derive(Debug, Default)]
pub struct Threads {
    by_id: BTreeMap<ChannelId, Arc<ThreadRow>>,
    by_starter: HashMap<MessageId, ChannelId>,
    deleted: VecDeque<ChannelId>,
    /// Counts live changes; a REST read notes it when it starts.
    clock: u64,
    /// The live change that last set each thread.
    live_at: BTreeMap<ChannelId, u64>,
    /// The post list that is being read.
    walk: Option<Walk>,
}

impl Threads {
    /// Thread `id`, when known.
    pub fn get(&self, id: ChannelId) -> Option<&Arc<ThreadRow>> {
        self.by_id.get(&id)
    }

    /// Every known thread, by id.
    pub fn all(&self) -> Arc<[Arc<ThreadRow>]> {
        self.by_id.values().cloned().collect()
    }

    /// The thread started on `message`, when known.
    pub fn of_starter(&self, message: MessageId) -> Option<&Arc<ThreadRow>> {
        self.get(*self.by_starter.get(&message)?)
    }

    /// The live-change count now: a REST read started now passes it to
    /// [`Threads::learn_read`].
    pub fn mark(&self) -> u64 {
        self.clock
    }

    /// Whether a live frame changed `id` after the read that noted `since`
    /// started (that read's copy of it is older).
    pub fn changed_since(&self, id: ChannelId, since: u64) -> bool {
        self.live_at.get(&id).is_some_and(|at| *at > since)
    }

    fn touch(&mut self, id: ChannelId) {
        self.clock += 1;
        self.live_at.insert(id, self.clock);
    }

    fn changed(&self) -> Vec<DeltaKind> {
        vec![DeltaKind::ThreadsChanged {
            threads: self.all(),
        }]
    }

    /// Takes `t`'s state; `following` `None` keeps what is known. `false`
    /// when nothing changed or the thread was deleted.
    fn put(&mut self, t: &ThreadInfo, following: Option<bool>) -> bool {
        if self.deleted.contains(&t.id) {
            return false;
        }
        let known = self.by_id.get(&t.id).and_then(|r| r.following);
        let mut row = ThreadRow::from_wire(t, following.or(known));
        let old = self.by_id.get(&t.id);
        // `ready.threads` sends a followed forum post without its post data.
        if row.post.is_none() {
            row.post = old.and_then(|o| o.post.clone());
        }
        if old.is_some_and(|old| **old == row) {
            return false;
        }
        if let Some(m) = old
            .and_then(|o| o.starter)
            .filter(|m| row.starter != Some(*m))
        {
            self.unlink(m, t.id);
        }
        if let Some(m) = row.starter {
            self.by_starter.insert(m, t.id);
        }
        self.by_id.insert(t.id, Arc::new(row));
        true
    }

    /// `message` no longer starts `id`.
    fn unlink(&mut self, message: MessageId, id: ChannelId) {
        if self.by_starter.get(&message) == Some(&id) {
            self.by_starter.remove(&message);
        }
    }

    /// A live `thread_changed`.
    pub fn learn<'a>(&mut self, list: impl IntoIterator<Item = &'a ThreadInfo>) -> Vec<DeltaKind> {
        let mut any = false;
        for t in list {
            if !self.deleted.contains(&t.id) {
                self.touch(t.id);
            }
            any |= self.put(t, None);
        }
        if any { self.changed() } else { Vec::new() }
    }

    /// Threads a REST read returned (history pages, the thread list, one
    /// thread). `since` is [`Threads::mark`] when the read started: a
    /// thread a live frame changed after that keeps the live state.
    pub fn learn_read<'a>(
        &mut self,
        list: impl IntoIterator<Item = &'a ThreadInfo>,
        since: u64,
    ) -> Vec<DeltaKind> {
        let mut any = false;
        for t in list {
            if !self.changed_since(t.id, since) {
                any |= self.put(t, None);
            }
        }
        if any { self.changed() } else { Vec::new() }
    }

    /// The thread `row`'s starter link should show: a deleted thread is
    /// dropped and a known thread on that message wins over the copy a
    /// REST read brought.
    pub fn starter_link(&self, message: MessageId, read: Option<ChannelId>) -> Option<ChannelId> {
        if let Some(t) = self.of_starter(message) {
            return Some(t.id);
        }
        read.filter(|t| !self.is_deleted(*t))
    }

    /// `thread_create_ok`: the creator follows it.
    pub fn created(&mut self, t: &ThreadInfo) -> Vec<DeltaKind> {
        if !self.deleted.contains(&t.id) {
            self.touch(t.id);
        }
        if self.put(t, Some(true)) {
            self.changed()
        } else {
            Vec::new()
        }
    }

    /// `ready.threads`: the followed threads, authoritative. `None` (a
    /// server without follows) leaves every follow unknown.
    pub fn apply_ready<'a>(
        &mut self,
        followed: Option<impl IntoIterator<Item = &'a ThreadInfo>>,
    ) -> Vec<DeltaKind> {
        self.deleted.clear();
        let Some(list) = followed else {
            return Vec::new();
        };
        for row in self.by_id.values_mut() {
            if row.following != Some(false) {
                let mut r = (**row).clone();
                r.following = Some(false);
                *row = Arc::new(r);
            }
        }
        for t in list {
            // As new as a live frame: a page read begun earlier must not
            // take the thread for gone.
            self.touch(t.id);
            self.put(t, Some(true));
        }
        self.changed()
    }

    /// `thread_follow_update` or `thread_follow_ok`'s state.
    pub fn apply_follow(&mut self, u: &ThreadFollowUpdate) -> Vec<DeltaKind> {
        if let Some(t) = u.thread.as_ref().filter(|_| u.following) {
            if !self.deleted.contains(&t.id) {
                self.touch(t.id);
            }
            return if self.put(t, Some(true)) {
                self.changed()
            } else {
                Vec::new()
            };
        }
        self.set_following(u.thread_id, u.following)
    }

    /// The viewer's follow of `id` is `following` now.
    pub fn set_following(&mut self, id: ChannelId, following: bool) -> Vec<DeltaKind> {
        let Some(row) = self.by_id.get_mut(&id) else {
            return Vec::new();
        };
        if row.following == Some(following) {
            return Vec::new();
        }
        let mut r = (**row).clone();
        r.following = Some(following);
        *row = Arc::new(r);
        self.changed()
    }

    /// `thread_deleted`. Returns the starter message the thread hung on,
    /// with the deltas.
    pub fn delete(&mut self, id: ChannelId) -> (Option<MessageId>, Vec<DeltaKind>) {
        if !self.deleted.contains(&id) {
            if self.deleted.len() >= RECENT_DELETES {
                self.deleted.pop_front();
            }
            self.deleted.push_back(id);
        }
        self.forget(id)
    }

    /// Drops `id` without remembering it as deleted: a later read may name
    /// it again. Returns what [`Threads::delete`] does.
    pub fn forget(&mut self, id: ChannelId) -> (Option<MessageId>, Vec<DeltaKind>) {
        match self.by_id.remove(&id) {
            Some(row) => {
                if let Some(m) = row.starter {
                    self.unlink(m, id);
                }
                (row.starter, self.changed())
            }
            None => (None, Vec::new()),
        }
    }

    /// Forgets the threads of a channel that is gone. Returns them with the
    /// deltas. They are not marked deleted: the channel may come back.
    pub fn remove_parent(&mut self, parent: ChannelId) -> (Vec<Arc<ThreadRow>>, Vec<DeltaKind>) {
        let gone: Vec<Arc<ThreadRow>> = (self.by_id.values())
            .filter(|t| t.parent == parent)
            .cloned()
            .collect();
        for t in &gone {
            self.by_id.remove(&t.id);
            if let Some(m) = t.starter {
                self.unlink(m, t.id);
            }
            self.live_at.remove(&t.id);
        }
        let out = if gone.is_empty() {
            Vec::new()
        } else {
            self.changed()
        };
        (gone, out)
    }

    /// Threads of a channel that came back, as they were; what is known by now
    /// stays.
    pub fn put_back(&mut self, rows: Vec<Arc<ThreadRow>>) -> Vec<DeltaKind> {
        let mut any = false;
        for t in rows {
            if self.by_id.contains_key(&t.id) || self.deleted.contains(&t.id) {
                continue;
            }
            if let Some(m) = t.starter {
                self.by_starter.insert(m, t.id);
            }
            self.by_id.insert(t.id, t);
            any = true;
        }
        if any { self.changed() } else { Vec::new() }
    }

    /// Whether `id` was deleted (a late frame about it is ignored).
    pub fn is_deleted(&self, id: ChannelId) -> bool {
        self.deleted.contains(&id)
    }
}

#[cfg(test)]
mod tests {
    use owncord_proto::payloads::ThreadPage;

    use super::*;
    use crate::history::ThreadQuery;

    fn info(id: i64, starter: i64, count: u32) -> ThreadInfo {
        serde_json::from_value(serde_json::json!({
            "id": id, "parent_id": 5, "name": "t", "owner_id": 1,
            "starter_message_id": starter, "archived": false, "locked": false,
            "auto_archive_minutes": 1440, "message_count": count,
            "last_message_at": null, "created_at": "2026-12-19T00:00:00Z"
        }))
        .unwrap()
    }

    fn cid(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }

    /// A post of forum 5 last written in at minute `at`.
    fn post(id: i64, at: u32, tag: i64) -> ThreadInfo {
        let mut t = info(id, 1, 1);
        t.starter_message_id = None;
        t.last_message_at = Some(owncord_proto::payloads::Timestamp(format!(
            "2026-12-19T00:{at:02}:00Z"
        )));
        t.post = Some(owncord_proto::payloads::PostInfo {
            tag_ids: TagId::new(tag).into_iter().collect(),
            first_message: None,
        });
        t
    }

    #[test]
    fn the_opening_message_of_a_post_is_no_reply() {
        let replies = |t: &ThreadInfo| ThreadRow::from_wire(t, None).replies();
        assert_eq!(replies(&info(9, 1, 1)), 1);
        assert_eq!(replies(&post(9, 1, 1)), 0);
    }

    #[test]
    fn a_first_page_without_a_known_post_drops_it() {
        let known = |t: &Threads| t.by_id.keys().map(|c| c.get()).collect::<Vec<_>>();
        let page = |list: Vec<ThreadInfo>, has_more| ThreadPage {
            threads: list.into(),
            has_more,
            next_before: String::new(),
        };
        let mut t = Threads::default();
        t.learn([
            &post(1, 1, 1),
            &post(3, 30, 1),
            &post(4, 40, 2),
            &post(5, 50, 1),
        ]);
        t.set_following(cid(5), true);
        let since = t.mark();
        t.learn([&post(6, 45, 1)]);
        let q = ThreadQuery::default();
        // Down to minute 20: 3 and 4 are gone; 1 is further down, 5 is
        // followed and 6 came after the read started.
        t.drop_missing(cid(5), &q, &page(vec![post(2, 20, 1)], true), since, None);
        assert_eq!(known(&t), [1, 5, 6]);
        // A read of one tag says nothing about a post without it.
        let tagged = ThreadQuery {
            tags: vec![TagId::new(2).unwrap()],
            ..q
        };
        let since = t.mark();
        t.drop_missing(cid(5), &tagged, &page(vec![], false), since, None);
        assert_eq!(known(&t), [1, 5, 6]);
        // The one that is open stays, and is said to be missing.
        let all = ThreadQuery::default();
        let end = page(vec![], false);
        let (_, missing) = t.drop_missing(cid(5), &all, &end, since, Some(cid(1)));
        assert_eq!((known(&t), missing), (vec![1, 5], true));
        let (_, missing) = t.drop_missing(cid(5), &all, &end, since, Some(cid(5)));
        assert_eq!((known(&t), missing), (vec![5], false));
    }

    /// Every page drops what it should name, and takes a post an earlier
    /// page named for listed: one that was reopened stands higher there than
    /// its last message says.
    #[test]
    fn a_later_page_drops_what_it_does_not_name() {
        let known = |t: &Threads| t.by_id.keys().map(|c| c.get()).collect::<Vec<_>>();
        let page = |list: Vec<ThreadInfo>, next: &str| ThreadPage {
            threads: list.into(),
            has_more: !next.is_empty(),
            next_before: next.into(),
        };
        let at = |before: &str| ThreadQuery {
            before: Some(before.into()),
            ..ThreadQuery::default()
        };
        let mut t = Threads::default();
        let reopened = post(7, 11, 1);
        t.learn([
            &post(1, 10, 1),
            &post(2, 20, 1),
            &post(3, 25, 1),
            &post(4, 50, 1),
            &reopened,
        ]);
        let since = t.mark();
        let first = page(vec![reopened.clone(), post(4, 50, 1)], "a");
        t.drop_missing(cid(5), &ThreadQuery::default(), &first, since, None);
        assert_eq!(known(&t), [1, 2, 3, 4, 7]);
        // A page that does not follow the last one is left alone.
        let second = page(vec![post(2, 20, 1), post(1, 10, 1)], "b");
        t.drop_missing(cid(5), &at("z"), &second, since, None);
        assert_eq!(known(&t), [1, 2, 3, 4, 7]);
        t.drop_missing(cid(5), &ThreadQuery::default(), &first, since, None);
        t.drop_missing(cid(5), &at("a"), &second, since, None);
        assert_eq!(known(&t), [1, 2, 4, 7]);
    }

    #[test]
    fn a_followed_post_keeps_its_post_data_over_ready() {
        let mut t = Threads::default();
        t.learn([&post(1, 1, 2)]);
        let mut bare = post(1, 1, 2);
        bare.post = None;
        t.apply_ready(Some(&[bare]));
        let row = &t.by_id[&cid(1)];
        assert_eq!(row.following, Some(true));
        assert!(row.post.as_ref().is_some_and(|p| p.tags.len() == 1));
    }

    #[test]
    fn a_locked_thread_is_the_moderators_alone() {
        let user = |n| UserId::new(n);
        let mut row = ThreadRow::from_wire(&info(91, 10, 0), None);
        // Without the parent's verdicts only the owner may manage.
        assert!(row.rights(None, user(1)).manage);
        assert!(!row.rights(None, user(1)).moderate);
        assert_eq!(row.rights(None, user(2)), ThreadRights::default());
        assert_eq!(row.rights(None, None), ThreadRights::default());
        assert!(row.may_write(ThreadRights::default()));
        row.locked = true;
        let owner = row.rights(None, user(1));
        assert_eq!(owner, ThreadRights::default());
        assert!(!row.may_write(owner));
        assert!(row.may_write(ThreadRights {
            manage: true,
            moderate: true,
        }));
    }

    #[test]
    fn a_read_started_before_a_live_change_does_not_undo_it() {
        let mut t = Threads::default();
        t.learn([&info(91, 10, 1)]);
        let since = t.mark();
        // Renamed live (message count 5) while the read was in flight.
        t.learn([&info(91, 10, 5)]);
        assert!(t.learn_read([&info(91, 10, 1)], since).is_empty());
        assert_eq!(t.get(cid(91)).unwrap().message_count, 5);
        // A read started after the change is taken.
        let later = t.mark();
        assert_eq!(t.learn_read([&info(91, 10, 7)], later).len(), 1);
        assert_eq!(t.get(cid(91)).unwrap().message_count, 7);
    }

    #[test]
    fn the_starter_link_follows_the_known_threads() {
        let mut t = Threads::default();
        let m = |n| MessageId::new(n).unwrap();
        // Created live after the read: the read's row had no link.
        t.created(&info(91, 10, 0));
        assert_eq!(t.starter_link(m(10), None), Some(cid(91)));
        // Deleted live after the read: the read's link is dropped.
        t.delete(cid(91));
        assert_eq!(t.starter_link(m(10), Some(cid(91))), None);
        assert_eq!(t.starter_link(m(11), Some(cid(92))), Some(cid(92)));
    }

    #[test]
    fn a_late_change_does_not_bring_a_deleted_thread_back() {
        let mut t = Threads::default();
        assert_eq!(t.learn([&info(91, 10, 1)]).len(), 1);
        assert!(
            t.learn([&info(91, 10, 1)]).is_empty(),
            "no change, no delta"
        );
        let (starter, d) = t.delete(cid(91));
        assert_eq!(starter, MessageId::new(10));
        assert_eq!(d.len(), 1);
        assert!(t.learn([&info(91, 10, 2)]).is_empty());
        assert!(t.get(cid(91)).is_none());
        // A full ready starts over.
        t.apply_ready(Some(&[]));
        assert!(!t.is_deleted(cid(91)));
    }

    #[test]
    fn follows_come_from_ready_create_and_updates_and_survive_changes() {
        let mut t = Threads::default();
        t.learn([&info(91, 10, 1), &info(92, 11, 1)]);
        assert_eq!(t.get(cid(91)).unwrap().following, None);
        t.apply_ready(Some(&[info(92, 11, 1)]));
        assert_eq!(t.get(cid(91)).unwrap().following, Some(false));
        assert_eq!(t.get(cid(92)).unwrap().following, Some(true));
        // A change keeps the follow.
        t.learn([&info(92, 11, 5)]);
        assert_eq!(t.get(cid(92)).unwrap().following, Some(true));
        assert_eq!(t.get(cid(92)).unwrap().message_count, 5);
        t.apply_follow(&ThreadFollowUpdate {
            thread_id: cid(92),
            following: false,
            thread: None,
        });
        assert_eq!(t.get(cid(92)).unwrap().following, Some(false));
        t.created(&info(93, 12, 0));
        assert_eq!(t.get(cid(93)).unwrap().following, Some(true));
        assert_eq!(
            t.of_starter(MessageId::new(12).unwrap()).unwrap().id,
            cid(93)
        );
    }
}
