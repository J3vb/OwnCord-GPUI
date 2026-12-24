//! The frames of the client and the answers to them.

use serde_json::{Value, json};
use tokio::time::{Duration, Instant};

use super::{Out, Server, text};
use crate::world::{ME, Msg, member, time};

impl Server {
    pub(super) fn on_client(&mut self, f: &Value) {
        let kind = f["type"].as_str().unwrap();
        let (p, id) = (&f["payload"], f["id"].as_str());
        let n = |key: &str| p[key].as_i64().unwrap_or(0);
        if !matches!(kind, "ping" | "presence_update" | "typing_start") {
            self.asked += 1;
        }
        match kind {
            "auth" => self.auth(p),
            "ping" => self.reply("pong", &Value::Null, None),
            "channel_focus" => {
                self.opened(p["channel_id"].as_i64());
                self.conn.as_mut().unwrap().focus = p["channel_id"].as_i64();
            }
            "thread_focus" => {
                self.opened(p["thread_id"].as_i64());
                self.thread_focus(p["thread_id"].as_i64());
            }
            "mark_read" | "mark_unread" => self.mark(kind, n("channel_id"), n("message_id"), id),
            "chat_send" => self.send(p, id),
            "chat_edit" | "chat_delete" => self.change(kind, p, id),
            "reaction_add" | "reaction_remove" => {
                if self.world.find(n("message_id")).is_none() {
                    return self.refuse("NOT_FOUND", id);
                }
                let add = kind == "reaction_add";
                self.react(n("message_id"), ME, p["emoji"].as_str().unwrap(), add);
            }
            "poll_vote" => self.poll_vote(p, id),
            "thread_create" => self.thread_create(n("message_id"), &p["name"], id),
            "thread_delete" => self.end_thread(n("thread_id")),
            "thread_follow" => self.thread_follow(n("thread_id"), p["follow"] == true, id),
            _ => {}
        }
    }

    /// Edits or deletes a message.
    fn change(&mut self, kind: &str, p: &Value, id: Option<&str>) {
        let msg = p["message_id"].as_i64().unwrap();
        let edit = kind == "chat_edit";
        let found = self.world.msg(msg).filter(|(_, m)| !edit || m.author == ME);
        match found {
            Some(_) if edit => self.edit(msg, p["content"].as_str().unwrap()),
            Some((ch, _)) => self.delete(ch, &[msg], ME, false),
            None => self.refuse("NOT_FOUND", id),
        }
    }

    fn poll_vote(&mut self, p: &Value, id: Option<&str>) {
        let msg = p["message_id"].as_i64().unwrap();
        let answer = p["answer_ids"][0].as_i64().unwrap_or(0);
        let Some(version) = self.vote(msg, ME, Some(answer)) else {
            return self.refuse("POLL_ENDED", id);
        };
        let ok = json!({"message_id": msg, "version": version, "answer_ids": p["answer_ids"]});
        self.reply_first("poll_vote_ok", &ok, id);
    }

    fn thread_follow(&mut self, thread: i64, on: bool, id: Option<&str>) {
        if !self.world.channels.contains_key(&thread) {
            return self.refuse("NOT_FOUND", id);
        }
        let ok = json!({"thread_id": thread, "following": on});
        self.reply("thread_follow_ok", &ok, id);
        self.follow(thread, on);
    }

    /// The answer to a command goes out before the event it caused; only a
    /// DM's event is queued already.
    fn reply_first(&mut self, kind: &str, payload: &Value, id: Option<&str>) {
        self.reply(kind, payload, id);
        if let Some(c) = &mut self.conn
            && let n = c.normal.len()
            && n >= 2
            && matches!(&c.normal[n - 2], Out::Sequenced(_, f) if f.by == ME)
        {
            c.normal.swap(n - 2, n - 1);
        }
    }

    fn thread_create(&mut self, starter: i64, name: &Value, id: Option<&str>) {
        let has = self.world.msg(starter).map(|(_, m)| m.thread);
        let made = match has {
            None => return self.refuse("NOT_FOUND", id),
            Some(Some(_)) => return self.refuse("THREAD_EXISTS", id),
            Some(None) => self.world.start_thread(starter, name.as_str().unwrap(), ME),
        };
        let info = self.world.thread_info(made.unwrap());
        self.reply("thread_create_ok", &json!({"thread": info}), id);
        self.thread_moved(made.unwrap());
    }

    fn thread_focus(&mut self, id: Option<i64>) {
        let known = id.filter(|id| self.world.channels.contains_key(id));
        if id.is_some() && known.is_none() {
            return self.refuse("NOT_FOUND", None);
        }
        self.conn.as_mut().unwrap().thread = known;
        if let Some(t) = known.and_then(|id| self.world.channel(id)) {
            if t.unread() > 0 {
                // Read here, and the client is not told.
                self.silent.extend(known);
            }
            t.read = t.read.max(t.last());
            let newest = t.newest;
            self.hint_read.insert(known.unwrap(), newest);
        }
    }

    fn mark(&mut self, kind: &str, ch: i64, msg: i64, id: Option<&str>) {
        let now = Instant::now();
        let second = |t: &Instant| now.duration_since(*t) < Duration::from_secs(1);
        self.marks.retain(second);
        if self.marks.len() >= 5 {
            if kind == "mark_unread" {
                self.refuse("RATE_LIMITED", id);
            }
            return;
        }
        self.marks.push_back(now);
        let Some(c) = self.world.channel(ch) else {
            return;
        };
        if kind == "mark_unread" {
            if !c.msgs.contains_key(&msg) {
                return self.refuse("NOT_FOUND", id);
            }
            c.read = msg - 1;
        }
        let to = if kind == "mark_unread" {
            0
        } else if msg == 0 {
            c.last()
        } else {
            msg
        };
        self.mark_read(ch, to);
    }

    fn send(&mut self, p: &Value, id: Option<&str>) {
        let ch = p["channel_id"].as_i64().unwrap();
        let cmid = p["client_message_id"].as_str().unwrap();
        let mut ok = json!({"timestamp": time(0), "client_message_id": cmid});
        if let Some(known) = self.receipts.get(cmid) {
            ok["message_id"] = json!(known);
            ok["deduplicated"] = json!(true);
            return self.reply("chat_send_ok", &ok, id);
        }
        let reply_to = p["reply_to"].as_i64();
        let Some(c) = self.world.channels.get(&ch) else {
            return self.refuse("NOT_FOUND", id);
        };
        if reply_to.is_some_and(|r| !c.msgs.contains_key(&r)) {
            return self.refuse("BAD_REQUEST", id);
        }
        let msg = Msg {
            author: ME,
            text: p["content"].as_str().unwrap().to_owned(),
            reply_to,
            ..Msg::default()
        };
        let made = self.post(ch, msg, Some(cmid));
        ok["message_id"] = json!(made);
        ok["timestamp"] = json!(time(made.unwrap()));
        self.reply_first("chat_send_ok", &ok, id);
    }

    fn auth(&mut self, p: &Value) {
        let last = p["last_seq"].as_u64().unwrap();
        let full = std::mem::take(&mut self.forget) || p["full_state"] == true;
        let resume = last > 0 && !full;
        let c = self.conn.as_mut().unwrap();
        c.authed = true;
        c.owes_ready = !resume;
        c.focus = p["active_channel_id"].as_i64();
        let source = if resume { "buffer" } else { "none" };
        let ok = json!({"user": member(ME), "server_name": "model", "motd": "",
                        "replay_source": source});
        c.wire.push_back(text("auth_ok", &ok, None, None));
        if resume {
            let missed = self.ring.iter().filter(|(seq, _)| *seq > last);
            for (seq, f) in missed {
                c.cseq += 1;
                let mut payload = f.payload.clone();
                if f.kind == "chat_message" {
                    payload["referenced_message"] = Value::Null;
                }
                let t = text(f.kind, &payload, Some((*seq, c.cseq)), None);
                c.wire.push_back(t);
            }
        }
    }
}
