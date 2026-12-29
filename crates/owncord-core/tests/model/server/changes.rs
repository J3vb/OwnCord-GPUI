//! What people do to the messages, and the events that follow.

use serde_json::json;
use tokio::time::Instant;

use super::{Out, Server};
use crate::world::{Kind, ME, Msg};

impl Server {
    pub fn post(&mut self, ch: i64, msg: Msg, cmid: Option<&str>) -> Option<i64> {
        let (by, mention) = (msg.author, msg.mention);
        if let Some(c) = self.conn.as_mut().filter(|c| !c.owes_ready) {
            // Counters from before this message go out before it.
            c.normal.extend(c.low.drain(..).map(Out::Plain));
        }
        let id = self.world.post(ch, msg)?;
        let mut row = self.world.row(ch, id, true)?;
        if let Some(c) = cmid {
            self.receipts.insert(c.to_owned(), id);
            row["client_message_id"] = json!(c);
        }
        self.emit("chat_message", row, ch, by, &[id]);
        let now = Instant::now();
        let mentioned = mention && by != ME;
        if mentioned {
            self.mentions.push((now, ch, id));
        }
        let h = self.hints.entry(ch).or_default();
        h.since.get_or_insert(now);
        h.latest = (id, by);
        if mentioned {
            h.mention = Some((id, by));
        }
        if matches!(self.world.channels[&ch].kind, Kind::Thread { .. }) {
            self.thread_moved(ch);
        }
        Some(id)
    }

    pub fn edit(&mut self, id: i64, content: &str) {
        let at = self.world.edit_time();
        let Some((ch, m)) = self.world.msg(id) else {
            return;
        };
        content.clone_into(&mut m.text);
        m.edited = Some(at.clone());
        let by = m.author;
        let mentions = if m.mention { vec![ME] } else { vec![] };
        let p = json!({
            "message_id": id, "channel_id": ch, "content": content, "edited_at": at,
            "mentions": mentions, "mention_roles": [], "mentions_everyone": false,
            "mentions_here": false,
        });
        self.emit("chat_edited", p, ch, by, &[id]);
    }

    /// Deletes messages of one channel, in one frame when `bulk`.
    pub fn delete(&mut self, ch: i64, ids: &[i64], by: i64, bulk: bool) {
        // Only the deleted messages are counted ahead of their time.
        self.count_mentions(|id| ids.contains(&id));
        let Some(c) = self.world.channel(ch) else {
            return;
        };
        let before = c.mentions();
        let gone: Vec<i64> = (ids.iter().copied())
            .filter(|id| c.msgs.remove(id).is_some())
            .collect();
        let lowered = c.mentions() != before;
        let thread = matches!(c.kind, Kind::Thread { .. });
        if gone.is_empty() {
            return;
        }
        if lowered {
            self.send_mentions(ch);
        }
        if bulk {
            let p = json!({"channel_id": ch, "ids": gone});
            self.emit("chat_bulk_deleted", p, ch, by, &gone);
        } else {
            for id in gone {
                let p = json!({"message_id": id, "channel_id": ch});
                self.emit("chat_deleted", p, ch, by, &[id]);
            }
        }
        if thread {
            self.thread_moved(ch);
        }
    }

    pub fn react(&mut self, id: i64, by: i64, emoji: &str, add: bool) {
        let Some((ch, m)) = self.world.msg(id) else {
            return;
        };
        let at = m.reactions.iter().position(|(e, _)| e == emoji);
        let changed = match at {
            Some(i) if add => m.reactions[i].1.insert(by),
            Some(i) => {
                let left = m.reactions[i].1.remove(&by);
                m.reactions.retain(|(_, who)| !who.is_empty());
                left
            }
            None if add => {
                m.reactions.push((emoji.to_owned(), [by].into()));
                true
            }
            None => false,
        };
        if changed {
            let action = if add { "add" } else { "remove" };
            let p = json!({"message_id": id, "channel_id": ch, "emoji": emoji,
                           "user_id": by, "action": action});
            self.emit("reaction_update", p, ch, by, &[id]);
        }
    }

    pub fn pin(&mut self, id: i64, by: i64, pinned: bool) {
        if let Some((ch, m)) = self.world.msg(id)
            && m.pinned != pinned
        {
            m.pinned = pinned;
            let p = json!({"message_id": id, "channel_id": ch, "pinned": pinned});
            self.emit("chat_pinned", p, ch, by, &[id]);
        }
    }

    /// A vote (0 takes it back) or, with `None`, the end of a poll. Returns
    /// the version after it, `None` when the poll is over or gone.
    pub fn vote(&mut self, id: i64, by: i64, answer: Option<i64>) -> Option<u64> {
        let (ch, m) = self.world.msg(id)?;
        let p = m.poll.as_mut().filter(|p| !p.ended)?;
        let before = p.votes.get(&by).copied().unwrap_or(0);
        match answer {
            Some(a) if a == before => return Some(p.version),
            Some(0) => {
                p.votes.remove(&by);
            }
            Some(a) => {
                p.votes.insert(by, a);
            }
            None => p.ended = true,
        }
        p.version += 1;
        let version = p.version;
        let mut f = json!({
            "channel_id": ch, "message_id": id, "version": version, "ended": p.ended,
            "total_voters": p.votes.len(), "counts": p.counts(), "ended_at": null,
        });
        if let Some(a) = answer {
            f["user_id"] = json!(by);
            f["answer_ids"] = json!(if a == 0 { vec![] } else { vec![a] });
        }
        self.emit("poll_update", f, ch, by, &[id]);
        Some(version)
    }

    pub fn end_thread(&mut self, id: i64) {
        let followed = self.world.channels.get(&id).is_some_and(|t| t.followed);
        let Some(parent) = self.world.end_thread(id) else {
            return;
        };
        self.threads.remove(&id);
        let p = json!({"channel_id": parent, "thread_id": id});
        if let Some(c) = self.conn.as_mut().filter(|c| c.thread == Some(id)) {
            c.thread = None;
            self.reply("thread_deleted", &p, None);
        }
        self.emit("thread_deleted", p, parent, 0, &[]);
        if followed {
            let update = json!({"thread_id": id, "following": false});
            self.low("thread_follow_update", &update);
        }
    }

    pub fn follow(&mut self, id: i64, follow: bool) {
        let info = self.world.thread_info(id);
        if let (Some(info), Some(t)) = (info, self.world.channel(id)) {
            if follow && !t.followed && t.unread() > 0 {
                // The client starts a thread followed by hand at nothing.
                self.silent.insert(id);
            }
            t.followed = follow;
            let mut update = json!({"thread_id": id, "following": follow});
            if follow {
                update["thread"] = info;
            }
            self.low("thread_follow_update", &update);
        }
    }

    /// The viewer read `ch` up to `to`, here or on another device.
    pub fn mark_read(&mut self, ch: i64, to: i64) {
        if let Some(c) = self.world.channel(ch) {
            c.read_to(to);
            self.hint_read.insert(ch, c.read);
            if c.unread() == 0 && !self.follows_lost.contains(&ch) {
                self.silent.remove(&ch);
            }
            let state = self.world.read_state(ch).unwrap();
            self.low("read_state", &state);
        }
    }
}
