//! Forums as the server keeps them (protocol.md "Forum posts"): a post is a
//! thread under a forum channel whose first message is its text.

use serde_json::{Value, json};

use super::{FakeServer, Out, State, frame, rows};

/// Threads per page when the reader names no number.
const PAGE: usize = 50;

/// Which posts a list read asks for.
pub(super) struct ListQuery {
    pub(super) archived: bool,
    pub(super) created: bool,
    pub(super) tags: Vec<i64>,
    pub(super) limit: Option<usize>,
    pub(super) before: Option<String>,
}

fn rank(t: &Value, created: bool) -> (String, i64) {
    let last = match t["last_message_at"].as_str() {
        Some(at) => at,
        None => t["created_at"].as_str().unwrap_or_default(),
    };
    let at = if created { "" } else { last };
    (at.to_owned(), t["id"].as_i64().unwrap_or(0))
}

fn preview(message: &Value) -> Value {
    let text = message["content"].as_str().unwrap_or_default();
    json!({
        "id": message["id"], "author_id": message["user"]["id"],
        "preview": text.chars().take(140).collect::<String>(), "deleted": false,
        "has_attachments": message["attachments"].as_array().is_some_and(|a| !a.is_empty())
    })
}

impl State {
    /// Stores a post of `author` last written in at `at`.
    fn store_post(
        &mut self,
        forum: i64,
        author: (i64, &str),
        (title, text): (&str, &str),
        (tags, files): (&Value, Vec<Value>),
        at: &str,
    ) -> (Value, Value) {
        let tid = self.next_thread;
        self.next_thread += 1;
        let mid = self.next_msg;
        self.next_msg += 1;
        let mut msg = rows::message(mid, tid, author.0, author.1, text);
        msg["attachments"] = json!(files);
        (self.messages.entry(tid).or_default()).insert(mid, msg.clone());
        let mut info = rows::thread(tid, forum, 0, author.0, title);
        info["starter_message_id"] = Value::Null;
        info["message_count"] = json!(1);
        info["last_message_at"] = json!(at);
        let tags = if tags.is_array() {
            tags.clone()
        } else {
            json!([])
        };
        info["post"] = json!({"tag_ids": tags, "first_message": preview(&msg)});
        self.threads.insert(tid, info.clone());
        (info, msg)
    }

    pub(super) fn forum_post_create(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        if self.script.swallow_sends {
            return;
        }
        if let Some(code) = self.script.refuse_sends {
            return self.refuse(conn, id, code);
        }
        let Some(account) = self.conns.get(&conn).and_then(|c| c.account.clone()) else {
            return;
        };
        let cmid = p["client_message_id"].as_str().unwrap_or_default();
        let key = (account.id, cmid.to_owned());
        if let Some((mid, _)) = self.receipts.get(&key).cloned() {
            let of = |t: &&Value| t["post"]["first_message"]["id"] == mid;
            let Some(info) = self.threads.values().find(of).cloned() else {
                return self.refuse(conn, id, "ALREADY_DELETED");
            };
            let ok = json!({"thread": info, "message_id": mid, "client_message_id": cmid,
                "deduplicated": true});
            return self.push(conn, frame("forum_post_create_ok", ok, None, None, id));
        }
        let channel = p["channel_id"].as_i64().unwrap_or(0);
        let forum = self.channels.iter().find(|c| c["id"] == channel);
        let forum = forum.map(|c| c["forum"].clone()).unwrap_or_default();
        let count = p["tag_ids"].as_array().map_or(0, Vec::len);
        let needs_tag = forum["require_tag"] == true && count == 0;
        if forum.is_null() || needs_tag || count > 5 {
            return self.refuse(conn, id, "BAD_REQUEST");
        }
        let (files, skipped) = self.attach(&p["attachments"]);
        let words = (
            p["name"].as_str().unwrap_or_default(),
            p["content"].as_str().unwrap_or_default(),
        );
        let author = (account.id, account.name.as_str());
        let what = (&p["tag_ids"], files);
        let (info, msg) = self.store_post(channel, author, words, what, "2026-12-20 10:00:00");
        let mid = msg["id"].as_i64().unwrap_or(0);
        self.receipts.insert(key, (mid, rows::WRITTEN.to_owned()));
        let tid = info["id"].as_i64().unwrap_or(0);
        self.follows.insert((account.id, tid));
        if std::mem::take(&mut self.script.cut_before_ack)
            && let Some(c) = self.conns.remove(&conn)
        {
            let _ = c.tx.try_send(Out::Cut);
        }
        if !self.script.drop_send_ok {
            let mut ok = json!({"thread": info, "message_id": mid, "client_message_id": cmid,
                "deduplicated": false});
            if !skipped.is_empty() {
                ok["skipped_attachment_ids"] = json!(skipped);
            }
            self.push(conn, frame("forum_post_create_ok", ok, None, None, id));
        }
        self.broadcast("thread_changed", json!({"thread": info}), Some(channel));
    }
}

impl FakeServer {
    /// Makes channel `channel` a forum with `tags` (ids 1, 2, ...).
    pub fn make_forum(&self, channel: i64, tags: &[&str], require_tag: bool) {
        let tags: Vec<Value> = (tags.iter().zip(1..))
            .map(|(name, id)| json!({"id": id, "name": name, "position": id}))
            .collect();
        let forum = json!({"tags": tags, "require_tag": require_tag,
            "default_auto_archive_minutes": 1440});
        self.patch_channel(channel, &json!({"type": "forum", "forum": forum}));
    }

    /// A post `author` wrote elsewhere, last active at `at`
    /// (`YYYY-MM-DD HH:MM:SS`); no frame reaches anyone. Returns its id.
    pub fn add_post(&self, forum: i64, author: i64, title: &str, tags: &[i64], at: &str) -> i64 {
        let mut st = self.lock();
        let name = format!("user{author}");
        let words = (title, "Opening text");
        let what = (&json!(tags), Vec::new());
        let (info, _) = st.store_post(forum, (author, &name), words, what, at);
        info["id"].as_i64().unwrap_or(0)
    }

    /// Takes a post away while nobody hears of it.
    pub fn drop_post(&self, post: i64) {
        self.lock().threads.remove(&post);
    }

    /// Archives a thread while nobody hears of it.
    pub fn archive_quietly(&self, thread: i64) {
        if let Some(t) = self.lock().threads.get_mut(&thread) {
            t["archived"] = json!(true);
        }
    }

    /// The titles of the posts of `forum`, in the order they were made.
    pub fn post_titles(&self, forum: i64) -> Vec<String> {
        (self.lock().threads.values())
            .filter(|t| t["parent_id"].as_i64() == Some(forum))
            .filter_map(|t| t["name"].as_str().map(str::to_owned))
            .collect()
    }

    /// One page of the threads of `parent`, as
    /// `GET /api/v1/channels/{id}/threads` answers.
    pub(super) fn thread_page(&self, parent: i64, q: &ListQuery) -> Value {
        let st = self.lock();
        let tagged = |t: &Value| {
            let has = t["post"]["tag_ids"].as_array();
            let has = has.into_iter().flatten().filter_map(Value::as_i64);
            q.tags.is_empty() || has.into_iter().any(|t| q.tags.contains(&t))
        };
        let mut list: Vec<&Value> = (st.threads.values())
            .filter(|t| t["parent_id"].as_i64() == Some(parent))
            .filter(|t| t["archived"].as_bool() == Some(q.archived) && tagged(t))
            .collect();
        list.sort_by_key(|t| std::cmp::Reverse(rank(t, q.created)));
        if let Some((at, id)) = q.before.as_deref().and_then(|b| b.split_once('|')) {
            let cursor = (at.to_owned(), id.parse().unwrap_or(0));
            list.retain(|t| rank(t, q.created) < cursor);
        }
        let limit = q.limit.unwrap_or(PAGE);
        let has_more = list.len() > limit;
        list.truncate(limit);
        let next = (list.last().filter(|_| has_more)).map(|t| rank(t, q.created));
        let next = next.map_or(String::new(), |(at, id)| format!("{at}|{id}"));
        json!({"threads": list, "has_more": has_more, "next_before": next})
    }
}
