//! What each user has read (protocol.md "Channel Focus and Read State"): the
//! counters of `ready` and `GET /dms`, the marks that move them, and the
//! hints about new messages in a channel a connection has not opened.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::Instant;

use super::{FakeServer, State, frame};

/// The most unread messages the server counts.
const MOST: usize = 100;
/// The least time between two `channel_activity` frames.
const HINT_EVERY: Duration = Duration::from_secs(1);

#[derive(Debug, Default)]
pub(super) struct Reads {
    /// How far each user read, by user and channel.
    pointers: HashMap<(i64, i64), i64>,
    /// The newest message a channel ever had, deleted or not.
    newest: HashMap<i64, i64>,
    /// Unread messages a DM has that no test posted, until the first mark.
    unposted: HashMap<i64, u32>,
    hints: Hints,
}

/// Messages nobody was told of yet.
#[derive(Debug, Default)]
struct Hints {
    /// The newest one of each channel, and who wrote it.
    pending: BTreeMap<i64, (i64, i64)>,
    sent_at: Option<Instant>,
    /// A task waits to send them.
    waiting: bool,
}

impl Reads {
    fn pointer(&self, user: i64, channel: i64) -> i64 {
        self.pointers.get(&(user, channel)).copied().unwrap_or(0)
    }

    /// `channel` got message `id` of `author`, who has read it.
    pub(super) fn written(&mut self, channel: i64, id: i64, author: i64) {
        self.newest.insert(channel, id);
        self.pointers.insert((author, channel), id);
    }

    /// The DM `channel` starts with `unread` messages that are not stored.
    pub(super) fn starts_with(&mut self, channel: i64, unread: u32) {
        self.unposted.insert(channel, unread);
    }
}

impl State {
    /// Gives a listed channel, DM or thread its newest message and the
    /// counters `user` has there; without one, of somebody who read nothing.
    pub(super) fn counted(&self, user: Option<i64>, channel: i64, mut row: Value) -> Value {
        let pointer = user.and_then(|u| self.reads.pointers.get(&(u, channel)));
        let unposted = match pointer {
            Some(_) => 0,
            None => self.reads.unposted.get(&channel).copied().unwrap_or(0) as usize,
        };
        let read = pointer.copied().unwrap_or(0);
        row["last_read_message_id"] = json!(read);
        row["unread_count"] = json!((unposted + self.after(channel, read)).min(MOST));
        if let Some((id, _)) = self.last_message(channel) {
            row["last_message_id"] = json!(id);
        }
        row
    }

    /// The newest message `channel` still has.
    pub(super) fn last_message(&self, channel: i64) -> Option<(i64, &Value)> {
        let (id, message) = self.messages.get(&channel)?.last_key_value()?;
        Some((*id, message))
    }

    fn after(&self, channel: i64, id: i64) -> usize {
        let list = self.messages.get(&channel);
        list.map_or(0, |m| m.range(id.saturating_add(1)..).count())
    }

    /// Moves `user`'s pointer and tells all their connections, also when it
    /// stays where it was.
    fn point(&mut self, user: i64, channel: i64, to: i64) {
        self.reads.pointers.insert((user, channel), to);
        let state = json!({"channel_id": channel, "last_read_message_id": to,
            "unread_count": self.after(channel, to).min(MOST), "mention_count": 0});
        self.send_to(&[user], &frame("read_state", state, None, None, None));
    }

    /// Reads up to `message_id`, or to the newest message without one. A
    /// mark never moves the pointer back.
    pub(super) fn mark_read(&mut self, conn: u64, p: &Value) {
        let Some(user) = self.author(conn) else {
            return;
        };
        let channel = p["channel_id"].as_i64().unwrap_or(0);
        let newest = self.reads.newest.get(&channel).copied().unwrap_or(0);
        let to = match p["message_id"].as_i64() {
            Some(id) => id.min(newest),
            None => self.last_message(channel).map_or(0, |(id, _)| id),
        };
        let to = to.max(self.reads.pointer(user, channel));
        self.point(user, channel, to);
    }

    pub(super) fn mark_unread(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let Some(user) = self.author(conn) else {
            return;
        };
        let channel = p["channel_id"].as_i64().unwrap_or(0);
        let mid = p["message_id"].as_i64().unwrap_or(0);
        let Some(list) = self.messages.get(&channel).filter(|m| m.contains_key(&mid)) else {
            return self.refuse(conn, id, "NOT_FOUND");
        };
        let before = list.range(..mid).next_back().map_or(0, |(k, _)| *k);
        self.point(user, channel, before);
    }

    /// Opens a channel on a connection. It is read to its newest message,
    /// and no frame says so, unless the client asks not to.
    pub(super) fn channel_focus(&mut self, conn: u64, p: &Value) {
        let channel = p["channel_id"].as_i64();
        if let Some(c) = self.conns.get_mut(&conn) {
            c.focus = channel;
        }
        if let (Some(user), Some(channel)) = (self.author(conn), channel)
            && p["read"] != false
        {
            let newest = self.last_message(channel).map_or(0, |(id, _)| id);
            self.reads.pointers.insert((user, channel), newest);
        }
    }

    /// `channel` got message `id` of `author`: the first hint in a while
    /// goes out at once, the others together when it is time again.
    pub(super) fn hint(&mut self, channel: i64, id: i64, author: i64) {
        self.reads.hints.pending.insert(channel, (id, author));
        let sent_at = self.reads.hints.sent_at;
        if sent_at.is_none_or(|t| t.elapsed() >= HINT_EVERY) {
            self.send_hints();
        }
    }

    /// One frame per connection: the channels it has not opened, whose newest
    /// message its user neither wrote nor read. Several new messages in a
    /// channel are one entry.
    fn send_hints(&mut self) {
        self.reads.hints.sent_at = Some(Instant::now());
        let pending = std::mem::take(&mut self.reads.hints.pending);
        let conns: Vec<(u64, i64, Option<i64>)> = (self.conns.iter())
            .filter_map(|(id, c)| Some((*id, c.account.as_ref()?.id, c.focus)))
            .collect();
        for (conn, user, focus) in conns {
            let entries: Vec<Value> = (pending.iter())
                .filter(|(channel, (id, author))| {
                    focus != Some(**channel)
                        && *author != user
                        && self.reads.pointer(user, **channel) < *id
                        && self.is_told_of(user, **channel)
                })
                .map(|(channel, (id, author))| {
                    json!({"channel_id": channel, "message_id": id, "author_id": author,
                        "mentions_you": false, "mentions_everyone": false})
                })
                .collect();
            if !entries.is_empty() {
                let hints = json!({ "channels": entries });
                self.push(conn, frame("channel_activity", hints, None, None, None));
            }
        }
    }

    /// Whether `user` gets hints about `channel`: about every channel and
    /// forum post, and about the threads they follow.
    fn is_told_of(&self, user: i64, channel: i64) -> bool {
        match self.threads.get(&channel) {
            Some(thread) => !thread["post"].is_null() || self.follows.contains(&(user, channel)),
            None => self.channels.iter().any(|c| c["id"] == channel),
        }
    }
}

impl FakeServer {
    /// The channels with a new message that hints have not told of yet.
    pub fn waiting_hints(&self) -> Vec<i64> {
        self.lock().reads.hints.pending.keys().copied().collect()
    }

    /// Sends the hints that have to wait once it is time for them.
    /// Before the first client came nobody waits for one.
    pub(super) fn send_hints_in_time(&self) {
        let Some(runtime) = self.runtime() else {
            return;
        };
        let at = {
            let mut st = self.lock();
            let hints = &mut st.reads.hints;
            let Some(sent_at) = hints.sent_at.filter(|_| !hints.pending.is_empty()) else {
                return;
            };
            if std::mem::replace(&mut hints.waiting, true) {
                return;
            }
            sent_at + HINT_EVERY
        };
        let server = self.clone();
        self.spawn(&runtime, async move {
            tokio::time::sleep_until(at).await;
            {
                let mut st = server.lock();
                st.reads.hints.waiting = false;
                st.send_hints();
            }
            server.touched();
        });
    }
}
