//! Messages: the `chat_send` a client makes, and what another user posts
//! or deletes.

use std::time::Duration;

use serde_json::{Value, json};

use super::{FakeServer, Out, State, frame, rows};

impl FakeServer {
    /// Another user posts in `channel`; returns the message id.
    pub fn post(&self, channel: i64, author: i64, text: &str) -> i64 {
        let mut st = self.lock();
        let id = st.next_msg;
        st.next_msg += 1;
        let msg = rows::message(id, channel, author, &format!("user{author}"), text);
        st.messages
            .entry(channel)
            .or_default()
            .insert(id, msg.clone());
        st.broadcast("chat_message", msg, Some(channel));
        drop(st);
        self.touched();
        id
    }

    /// Another user's message that no connection hears of: only a read of
    /// the channel returns it.
    pub fn post_unheard(&self, channel: i64, author: i64, text: &str) -> i64 {
        let mut st = self.lock();
        let id = st.next_msg;
        st.next_msg += 1;
        let msg = rows::message(id, channel, author, &format!("user{author}"), text);
        st.messages.entry(channel).or_default().insert(id, msg);
        drop(st);
        self.touched();
        id
    }

    /// Deletes a message.
    pub fn delete(&self, channel: i64, id: i64) {
        let mut st = self.lock();
        if let Some(m) = st.messages.get_mut(&channel) {
            m.remove(&id);
        }
        st.broadcast(
            "chat_deleted",
            json!({"message_id": id, "channel_id": channel}),
            Some(channel),
        );
        drop(st);
        self.touched();
    }
}

impl State {
    pub(super) fn chat_send(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        if self.script.swallow_sends {
            return;
        }
        if let Some(code) = self.script.refuse_sends {
            self.push(
                conn,
                frame(
                    "error",
                    json!({"code": code, "message": "refused"}),
                    None,
                    None,
                    id,
                ),
            );
            return;
        }
        let Some(account) = self.conns.get(&conn).and_then(|c| c.account.clone()) else {
            return;
        };
        let channel = p["channel_id"].as_i64().unwrap_or(0);
        let cmid = p["client_message_id"].as_str().map(str::to_owned);
        let refuse = |st: &mut Self, code: &str| {
            let e = json!({"code": code, "message": "not sent"});
            st.push(conn, frame("error", e, None, None, id));
        };
        // As the server's limiters: the rate counts retries too, slow mode
        // only a message that is new.
        let now = tokio::time::Instant::now();
        let recent = self.sends_at.entry(account.id).or_default();
        recent.retain(|t| now.saturating_duration_since(*t) < Duration::from_secs(1));
        if recent.len() >= 10 {
            return refuse(self, "RATE_LIMITED");
        }
        recent.push_back(now);
        if let Some(c) = &cmid
            && let Some((mid, ts)) = self.receipts.get(&(account.id, c.clone())).cloned()
        {
            let mut ok = json!({"message_id": mid, "timestamp": ts, "client_message_id": c, "deduplicated": true});
            // The answer to a retry names the files left out as well.
            let skipped = self.replay_skipped(mid, &p["attachments"]);
            if !skipped.is_empty() {
                ok["skipped_attachment_ids"] = json!(skipped);
            }
            self.push(conn, frame("chat_send_ok", ok, None, None, id));
            return;
        }
        let (files, skipped) = self.attach(&p["attachments"]);
        if files.is_empty() && !skipped.is_empty() && p["content"] == "" {
            self.push(
                conn,
                frame(
                    "error",
                    json!({"code": "ATTACHMENTS_UNAVAILABLE", "message": "no file is available"}),
                    None,
                    None,
                    id,
                ),
            );
            return;
        }
        let held = self
            .channels
            .iter()
            .find(|c| c["id"] == channel && c["can_bypass_slow_mode"] == false)
            .and_then(|c| c["slow_mode"].as_u64())
            .unwrap_or(0);
        let key = (account.id, channel);
        if self
            .slow_at
            .get(&key)
            .is_some_and(|t| now.saturating_duration_since(*t) < Duration::from_secs(held))
        {
            return refuse(self, "SLOW_MODE");
        }
        self.slow_at.insert(key, now);
        let mid = self.next_msg;
        self.next_msg += 1;
        let ts = rows::WRITTEN.to_owned();
        let text = p["content"].as_str().unwrap_or_default();
        let mut msg = rows::message(mid, channel, account.id, &account.name, text);
        msg["attachments"] = json!(files);
        if let Some(parent) = p["reply_to"].as_i64() {
            msg["reply_to"] = json!(parent);
            if let Some((_, m)) = self.find(parent) {
                let text: String = m["content"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(100)
                    .collect();
                msg["referenced_message"] = json!({
                    "id": parent, "user": rows::author(&m["user"]), "content": text,
                    "deleted": false, "has_attachments": false
                });
            }
        }
        self.messages
            .entry(channel)
            .or_default()
            .insert(mid, msg.clone());
        // Only history says how large a picture and how long a voice message is.
        for file in msg["attachments"].as_array_mut().into_iter().flatten() {
            if let Some(file) = file.as_object_mut() {
                for key in ["width", "height", "duration_ms", "waveform"] {
                    file.remove(key);
                }
            }
        }
        if let Some(c) = &cmid {
            self.receipts
                .insert((account.id, c.clone()), (mid, ts.clone()));
            msg["client_message_id"] = json!(c);
        }
        if std::mem::take(&mut self.script.cut_before_ack)
            && let Some(c) = self.conns.remove(&conn)
        {
            let _ = c.tx.try_send(Out::Cut);
        }
        if !self.script.drop_send_ok {
            let mut ok = json!({"message_id": mid, "timestamp": ts});
            if let Some(c) = &cmid {
                ok["client_message_id"] = json!(c);
            }
            if !skipped.is_empty() {
                ok["skipped_attachment_ids"] = json!(skipped);
            }
            self.push(conn, frame("chat_send_ok", ok, None, None, id));
        }
        self.broadcast("chat_message", msg, Some(channel));
    }
}
