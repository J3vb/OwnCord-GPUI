//! What is true: the conversations as the server's database holds them, and
//! the frames and replies it writes about them.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

/// The viewer.
pub const ME: i64 = 1;
/// The text channels.
pub const TEXT: [i64; 2] = [1, 2];
/// The DM with user 2.
pub const DM: i64 = 9;
/// Threads get their ids from here.
pub const FIRST_THREAD: i64 = 100;
/// Messages per page. Small, so that a few messages already make several
/// pages; the client does not count on a size.
pub const PAGE: usize = 5;

/// A stored time, one a second.
pub fn time(n: i64) -> String {
    format!(
        "2026-12-16 {:02}:{:02}:{:02}",
        n / 3600,
        n / 60 % 60,
        n % 60
    )
}

#[derive(Debug, Clone, Default)]
pub struct Poll {
    /// The answer each voter picked.
    pub votes: BTreeMap<i64, i64>,
    pub version: u64,
    pub ended: bool,
}

impl Poll {
    pub fn count(&self, answer: i64) -> usize {
        self.votes.values().filter(|a| **a == answer).count()
    }

    pub fn counts(&self) -> Value {
        json!([1, 2].map(|a| json!({"answer_id": a, "count": self.count(a)})))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Msg {
    pub author: i64,
    pub text: String,
    pub edited: Option<String>,
    pub reactions: Vec<(String, BTreeSet<i64>)>,
    pub pinned: bool,
    pub reply_to: Option<i64>,
    /// Names the viewer.
    pub mention: bool,
    pub thread: Option<i64>,
    pub poll: Option<Poll>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Dm,
    Thread { parent: i64, starter: i64 },
}

#[derive(Debug, Clone)]
pub struct Channel {
    pub kind: Kind,
    pub name: String,
    /// The live messages.
    pub msgs: BTreeMap<i64, Msg>,
    /// The newest message, deleted ones included.
    pub newest: i64,
    /// The viewer's read pointer.
    pub read: i64,
    /// The mentions of the viewer that were counted.
    pub receipts: BTreeSet<i64>,
    /// The viewer follows it (threads only).
    pub followed: bool,
}

impl Channel {
    pub fn new(kind: Kind, name: &str) -> Self {
        Self {
            kind,
            name: name.to_owned(),
            msgs: BTreeMap::new(),
            newest: 0,
            read: 0,
            receipts: BTreeSet::new(),
            followed: false,
        }
    }

    pub fn last(&self) -> i64 {
        self.msgs.keys().next_back().copied().unwrap_or(0)
    }

    pub fn unread(&self) -> usize {
        self.msgs.range(self.read + 1..).count().min(100)
    }

    pub fn mentions(&self) -> usize {
        let live = |id: &&i64| self.msgs.contains_key(*id);
        self.receipts.range(self.read + 1..).filter(live).count()
    }

    pub fn read_to(&mut self, id: i64) {
        self.read = self.read.max(id.min(self.newest));
    }
}

#[derive(Debug, Default)]
pub struct World {
    pub channels: BTreeMap<i64, Channel>,
    next_msg: i64,
    next_thread: i64,
    edits: i64,
}

impl World {
    pub fn new() -> Self {
        let mut w = Self {
            next_thread: FIRST_THREAD,
            ..Self::default()
        };
        for id in TEXT {
            w.channels.insert(id, Channel::new(Kind::Text, "text"));
        }
        w.channels.insert(DM, Channel::new(Kind::Dm, ""));
        w
    }

    pub fn channel(&mut self, id: i64) -> Option<&mut Channel> {
        self.channels.get_mut(&id)
    }

    /// The channel of a live message.
    pub fn find(&self, msg: i64) -> Option<i64> {
        let holds = |(id, c): (&i64, &Channel)| c.msgs.contains_key(&msg).then_some(*id);
        self.channels.iter().find_map(holds)
    }

    pub fn msg(&mut self, msg: i64) -> Option<(i64, &mut Msg)> {
        let ch = self.find(msg)?;
        Some((ch, self.channels.get_mut(&ch)?.msgs.get_mut(&msg)?))
    }

    /// Stores a message; its author has read that far.
    pub fn post(&mut self, ch: i64, msg: Msg) -> Option<i64> {
        self.next_msg += 1;
        let id = self.next_msg;
        let c = self.channels.get_mut(&ch)?;
        c.newest = id;
        if msg.author == ME {
            c.read = id;
        }
        c.followed |= msg.author == ME || msg.mention;
        c.msgs.insert(id, msg);
        Some(id)
    }

    /// The time of the next edit.
    pub fn edit_time(&mut self) -> String {
        self.edits += 1;
        time(40_000 + self.edits)
    }

    pub fn start_thread(&mut self, starter: i64, name: &str, by: i64) -> Option<i64> {
        let id = self.next_thread;
        let (parent, m) = self.msg(starter)?;
        m.thread = Some(id);
        self.next_thread += 1;
        let mut t = Channel::new(Kind::Thread { parent, starter }, name);
        t.followed = by == ME;
        self.channels.insert(id, t);
        Some(id)
    }

    /// The channel of a thread and its first message there.
    pub fn starter(&self, thread: i64) -> Option<(i64, i64)> {
        match self.channels.get(&thread)?.kind {
            Kind::Thread { parent, starter } => Some((parent, starter)),
            _ => None,
        }
    }

    pub fn end_thread(&mut self, id: i64) -> Option<i64> {
        let (parent, starter) = self.starter(id)?;
        self.channels.remove(&id);
        if let Some((_, m)) = self.msg(starter) {
            m.thread = None;
        }
        Some(parent)
    }

    pub fn threads(&self) -> impl Iterator<Item = (i64, &Channel)> {
        let thread = |c: &Channel| matches!(c.kind, Kind::Thread { .. });
        (self.channels.iter())
            .filter(move |(_, c)| thread(c))
            .map(|(id, c)| (*id, c))
    }

    pub fn thread_info(&self, id: i64) -> Option<Value> {
        let t = self.channels.get(&id)?;
        let Kind::Thread { parent, starter } = t.kind else {
            return None;
        };
        let last = t.msgs.keys().next_back();
        Some(json!({
            "id": id, "parent_id": parent, "name": t.name, "owner_id": ME,
            "starter_message_id": starter, "archived": false, "locked": false,
            "auto_archive_minutes": 1440, "message_count": t.msgs.len(),
            "last_message_at": last.map(|m| time(*m)), "created_at": time(id),
        }))
    }

    /// A message as the history routes write it, or (`live`) as a frame.
    pub fn row(&self, ch: i64, id: i64, live: bool) -> Option<Value> {
        let c = self.channels.get(&ch)?;
        let m = c.msgs.get(&id)?;
        let mut v = json!({
            "id": id, "channel_id": ch, "user": user(m.author),
            "content": m.text, "timestamp": time(id),
            "reply_to": m.reply_to, "referenced_message": null,
            "attachments": [], "pinned": m.pinned, "mention_roles": [],
            "mentions": if m.mention { vec![ME] } else { vec![] },
            "mentions_everyone": false,
            "reactions": m.reactions.iter().map(|(e, by)| json!({
                "emoji": e, "count": by.len(), "me": by.contains(&ME),
            })).collect::<Vec<_>>(),
        });
        if let Some(parent) = m.reply_to {
            v["referenced_message"] = match c.msgs.get(&parent) {
                Some(p) => json!({
                    "id": parent, "user": user(p.author), "content": p.text,
                    "deleted": false, "has_attachments": false,
                }),
                None => json!({
                    "id": parent, "user": null, "content": "",
                    "deleted": true, "has_attachments": false,
                }),
            };
        }
        if let Some(p) = &m.poll {
            let me = p.votes.get(&ME).filter(|_| !live);
            v["poll"] = json!({
                "question": "?", "allow_multiselect": false, "ended": p.ended,
                "answers": [{"answer_id": 1, "text": "a"}, {"answer_id": 2, "text": "b"}],
                "expires_at": "2030-01-01 00:00:00",
                "results": {
                    "version": p.version, "total_voters": p.votes.len(),
                    "counts": p.counts(), "me": me.into_iter().collect::<Vec<_>>(),
                },
            });
        }
        if live {
            v["mentions_here"] = json!(false);
        } else {
            v["edited_at"] = json!(m.edited);
            v["deleted"] = json!(false);
            if let Some(t) = m.thread {
                v["thread"] = self.thread_info(t)?;
            }
        }
        Some(v)
    }

    fn rows<'a>(&self, ch: i64, ids: impl Iterator<Item = &'a i64>) -> Vec<Value> {
        ids.filter_map(|id| self.row(ch, *id, false)).collect()
    }

    /// A page before `before`, newest first; it holds `limit` at most.
    pub fn page_before(&self, ch: i64, before: i64, limit: usize) -> Option<Value> {
        let c = self.channels.get(&ch)?;
        let ids = c.msgs.range(..before).map(|(id, _)| id).rev();
        Some(json!({
            "messages": self.rows(ch, ids.clone().take(limit)),
            "has_more": ids.count() > limit,
        }))
    }

    /// A page after `after`, oldest first.
    pub fn page_after(&self, ch: i64, after: i64) -> Option<Value> {
        let c = self.channels.get(&ch)?;
        let ids = c.msgs.range(after + 1..).map(|(id, _)| id);
        Some(json!({
            "messages": self.rows(ch, ids.clone().take(PAGE)),
            "has_more": ids.count() > PAGE,
        }))
    }

    /// The messages around a live one.
    pub fn page_around(&self, ch: i64, id: i64) -> Option<Value> {
        let c = self.channels.get(&ch)?;
        c.msgs.get(&id)?;
        let before = c.msgs.range(..id).map(|(id, _)| id).rev();
        let after = c.msgs.range(id + 1..).map(|(id, _)| id);
        let half = PAGE / 2;
        let mut ids: Vec<&i64> = before.clone().take(half).collect();
        ids.reverse();
        ids.push(&id);
        ids.extend(after.clone().take(half));
        Some(json!({
            "messages": self.rows(ch, ids.into_iter()),
            "has_more_before": before.count() > half,
            "has_more_after": after.count() > half,
        }))
    }

    pub fn read_state(&self, ch: i64) -> Option<Value> {
        let c = self.channels.get(&ch)?;
        Some(json!({
            "channel_id": ch, "last_read_message_id": c.read,
            "unread_count": c.unread(), "mention_count": c.mentions(),
        }))
    }

    pub fn dm_channels(&self) -> Vec<Value> {
        let dms = self.channels.iter().filter(|(_, c)| c.kind == Kind::Dm);
        dms.map(|(id, c)| {
            let last = c.msgs.iter().next_back();
            json!({
                "channel_id": id, "name": "", "is_group": false, "recipient": dm_user(2),
                "recipients": [dm_user(2)], "icon": "",
                "last_message_id": last.map(|(id, _)| id),
                "last_message": last.map_or("", |(_, m)| &m.text),
                "last_message_at": last.map(|(id, _)| time(*id)).unwrap_or_default(),
                "unread_count": c.unread(), "mention_count": c.mentions(),
                "last_read_message_id": c.read,
            })
        })
        .collect()
    }

    pub fn ready(&self) -> Value {
        let text = self.channels.iter().filter(|(_, c)| c.kind == Kind::Text);
        let channels = text.map(|(id, c)| {
            json!({
                "id": id, "name": c.name, "type": "text", "position": id,
                "can_send": true, "can_attach": true, "can_react": true, "can_pin": true,
                "can_delete_others": true, "can_bypass_slow_mode": true, "slow_mode": 0,
                "unread_count": c.unread(), "mention_count": c.mentions(),
                "last_message_id": c.last(), "last_read_message_id": c.read,
            })
        });
        let threads = self.threads().filter(|(_, t)| t.followed).map(|(id, t)| {
            json!({
                "thread": self.thread_info(id), "last_message_id": t.last(),
                "last_read_message_id": t.read, "unread_count": t.unread(),
                "mention_count": t.mentions(),
            })
        });
        json!({
            "capabilities": {
                "message_retry_window_seconds": 86400, "message_retry_floor_ms": 0,
                "threads": true, "thread_follows": true,
            },
            "server_name": "model", "motd": "", "server_time_ms": 1_800_000_000_000_u64,
            "channels": channels.collect::<Vec<_>>(), "dm_channels": self.dm_channels(),
            "threads": threads.collect::<Vec<_>>(), "voice_states": [], "roles": [],
            "members": [member(ME), member(2), member(3)],
        })
    }
}

fn user(id: i64) -> Value {
    json!({"id": id, "username": format!("u{id}")})
}

fn dm_user(id: i64) -> Value {
    json!({
        "id": id, "username": format!("u{id}"), "display_name": "", "avatar": "",
        "status": "online",
    })
}

pub fn member(id: i64) -> Value {
    json!({
        "id": id, "username": format!("u{id}"), "display_name": null, "avatar": null,
        "role": "member", "role_ids": [4], "status": "online", "about": null,
        "banner": null, "banner_color": null, "custom_status": null,
        "custom_status_expires_at": null,
    })
}
