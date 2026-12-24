//! Message actions on the fake server: edit, delete, reactions and pins,
//! answered the way OwnCord answers them (a broadcast to the channel's
//! subscribers, or an `error` carrying the request id).

use std::collections::BTreeSet;

use owncord_core::ApiError;
use serde_json::{Value, json};

use super::{FakeServer, State, frame, rows};

impl State {
    pub(super) fn find(&self, id: i64) -> Option<(i64, &Value)> {
        self.messages
            .iter()
            .find_map(|(ch, m)| m.get(&id).map(|v| (*ch, v)))
    }

    pub(super) fn author(&self, conn: u64) -> Option<i64> {
        self.conns
            .get(&conn)
            .and_then(|c| c.account.as_ref())
            .map(|a| a.id)
    }

    pub(super) fn refuse(&mut self, conn: u64, id: Option<&str>, code: &str) {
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
    }

    pub(super) fn chat_edit(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let Some(user) = self.author(conn) else {
            return;
        };
        let mid = p["message_id"].as_i64().unwrap_or(0);
        let Some((channel, msg)) = self.find(mid) else {
            return self.refuse(conn, id, "NOT_FOUND");
        };
        if msg["user"]["id"].as_i64() != Some(user) {
            return self.refuse(conn, id, "FORBIDDEN");
        }
        let edited_at = rows::EDITED;
        if let Some(m) = self
            .messages
            .get_mut(&channel)
            .and_then(|m| m.get_mut(&mid))
        {
            m["content"] = p["content"].clone();
            m["edited_at"] = json!(edited_at);
        }
        self.broadcast(
            "chat_edited",
            json!({"message_id": mid, "channel_id": channel, "content": p["content"],
                   "edited_at": edited_at, "mentions": [], "mention_roles": [],
                   "mentions_everyone": false, "mentions_here": false}),
            Some(channel),
        );
    }

    /// Every mark that is taken is answered, also one that moves nothing.
    pub(super) fn mark_read(&mut self, conn: u64, p: &Value) {
        let me = self.author(conn);
        let channel = p["channel_id"].as_i64().unwrap_or(0);
        let mid = p["message_id"].as_i64().unwrap_or(0);
        let after = self.messages.get(&channel).into_iter();
        let unread = after
            .flat_map(|m| m.range(mid.saturating_add(1)..))
            .filter(|(_, m)| m["user"]["id"].as_i64() != me)
            .count();
        let state = json!({"channel_id": channel, "last_read_message_id": mid,
            "unread_count": unread, "mention_count": 0});
        self.push(conn, frame("read_state", state, None, None, None));
    }

    pub(super) fn mark_unread(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let channel = p["channel_id"].as_i64().unwrap_or(0);
        let mid = p["message_id"].as_i64().unwrap_or(0);
        let Some(list) = self.messages.get(&channel).filter(|m| m.contains_key(&mid)) else {
            return self.refuse(conn, id, "NOT_FOUND");
        };
        let before = list.range(..mid).next_back().map_or(0, |(k, _)| *k);
        let state = json!({"channel_id": channel, "last_read_message_id": before,
            "unread_count": list.range(mid..).count(), "mention_count": 0});
        self.push(conn, frame("read_state", state, None, None, None));
    }

    pub(super) fn chat_delete(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let Some(user) = self.author(conn) else {
            return;
        };
        let mid = p["message_id"].as_i64().unwrap_or(0);
        let Some((channel, msg)) = self.find(mid) else {
            return self.refuse(conn, id, "NOT_FOUND");
        };
        if msg["user"]["id"].as_i64() != Some(user) {
            return self.refuse(conn, id, "FORBIDDEN");
        }
        if let Some(m) = self.messages.get_mut(&channel) {
            m.remove(&mid);
            // Replies keep a redacted snippet, as the server reads them.
            for reply in m.values_mut() {
                if reply["referenced_message"]["id"].as_i64() == Some(mid) {
                    reply["referenced_message"] = json!({
                        "id": mid, "user": null, "content": "",
                        "deleted": true, "has_attachments": false
                    });
                }
            }
        }
        self.broadcast(
            "chat_deleted",
            json!({"message_id": mid, "channel_id": channel}),
            Some(channel),
        );
    }

    pub(super) fn reaction(&mut self, conn: u64, p: &Value, id: Option<&str>, add: bool) {
        let Some(user) = self.author(conn) else {
            return;
        };
        if add && self.script.refuse_reactions {
            return self.refuse(conn, id, "REACTION_LIMIT");
        }
        match &mut self.script.reaction_budget {
            Some(0) => return self.refuse(conn, id, "RATE_LIMITED"),
            Some(n) => *n -= 1,
            None => {}
        }
        let mid = p["message_id"].as_i64().unwrap_or(0);
        let emoji = p["emoji"].as_str().unwrap_or_default().to_owned();
        if self.find(mid).is_none() {
            return self.refuse(conn, id, "NOT_FOUND");
        }
        self.react(mid, user, &emoji, add);
    }

    /// Applies one reaction change and broadcasts it; nothing when it
    /// changes nothing (as the server's idempotent store).
    pub(super) fn react(&mut self, mid: i64, user: i64, emoji: &str, add: bool) {
        let Some((channel, _)) = self.find(mid) else {
            return;
        };
        let list = self.reactions.entry(mid).or_default();
        let at = list.iter().position(|(e, _)| e == emoji);
        let changed = match (add, at) {
            (true, Some(i)) => list[i].1.insert(user),
            (true, None) => {
                list.push((emoji.to_owned(), BTreeSet::from([user])));
                true
            }
            (false, Some(i)) => {
                let removed = list[i].1.remove(&user);
                if list[i].1.is_empty() {
                    list.remove(i);
                }
                removed
            }
            (false, None) => false,
        };
        if changed {
            let action = if add { "add" } else { "remove" };
            self.broadcast(
                "reaction_update",
                json!({"message_id": mid, "channel_id": channel, "emoji": emoji,
                       "user_id": user, "action": action}),
                Some(channel),
            );
        }
    }
}

impl FakeServer {
    /// Another user's reaction change, as if sent from their client.
    pub fn react(&self, message: i64, user: i64, emoji: &str, add: bool) {
        self.lock().react(message, user, emoji, add);
        self.touched();
    }

    /// Users reacting with `emoji` to `message`.
    pub fn reaction_count(&self, message: i64, emoji: &str) -> usize {
        self.lock()
            .reactions
            .get(&message)
            .and_then(|l| l.iter().find(|(e, _)| e == emoji))
            .map_or(0, |(_, users)| users.len())
    }

    /// The stored text of `message`.
    pub fn content(&self, message: i64) -> Option<String> {
        let st = self.lock();
        st.find(message)
            .and_then(|(_, m)| m["content"].as_str().map(str::to_owned))
    }

    /// Messages as the REST routes write them, with `reactions` as `viewer`
    /// sees them.
    pub(super) fn with_reactions(&self, msgs: Vec<Value>, viewer: Option<i64>) -> Vec<Value> {
        let st = self.lock();
        msgs.into_iter()
            .map(|m| {
                let mut m = rows::as_history(m);
                let id = m["id"].as_i64().unwrap_or(0);
                let list: Vec<Value> = st
                    .reactions
                    .get(&id)
                    .map(|l| {
                        l.iter()
                            .map(|(e, users)| {
                                json!({"emoji": e, "count": users.len(),
                                       "me": viewer.is_some_and(|v| users.contains(&v))})
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                m["reactions"] = json!(list);
                m
            })
            .collect()
    }

    pub(super) fn set_pinned(&self, channel: i64, mid: i64, pinned: bool) -> Result<(), ApiError> {
        let mut st = self.lock();
        let Some(m) = st.messages.get_mut(&channel).and_then(|m| m.get_mut(&mid)) else {
            return Err(ApiError::BadReply);
        };
        m["pinned"] = json!(pinned);
        st.broadcast(
            "chat_pinned",
            json!({"message_id": mid, "channel_id": channel, "pinned": pinned}),
            Some(channel),
        );
        drop(st);
        self.touched();
        Ok(())
    }

    pub(super) fn pinned(&self, channel: i64) -> Vec<Value> {
        let st = self.lock();
        st.messages
            .get(&channel)
            .map(|m| {
                m.values()
                    .rev()
                    .filter(|v| v["pinned"].as_bool() == Some(true))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Who reacted to `mid` with `emoji`, in user id order.
    pub(super) fn reaction_users(&self, mid: i64, emoji: &str) -> Vec<Value> {
        let st = self.lock();
        st.reactions
            .get(&mid)
            .and_then(|l| l.iter().find(|(e, _)| e == emoji))
            .map(|(_, users)| {
                users
                    .iter()
                    .map(|u| json!({"id": u, "username": format!("user{u}"), "avatar": ""}))
                    .collect()
            })
            .unwrap_or_default()
    }
}
