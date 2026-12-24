//! Threads as the server keeps them (protocol.md "Threads"): create,
//! update, delete and follow over the socket, and the list and by-id reads.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{FakeServer, State, frame, rows};

impl State {
    fn thread_of_starter(&self, mid: i64) -> Option<(i64, &Value)> {
        self.threads
            .iter()
            .find(|(_, t)| t["starter_message_id"].as_i64() == Some(mid))
            .map(|(id, t)| (*id, t))
    }

    /// Writes `info` back onto its starter message, as history carries it.
    fn store_thread(&mut self, info: Value) {
        let id = info["id"].as_i64().unwrap_or(0);
        if let Some(mid) = info["starter_message_id"].as_i64()
            && let Some(parent) = info["parent_id"].as_i64()
            && let Some(m) = self.messages.get_mut(&parent).and_then(|m| m.get_mut(&mid))
        {
            m["thread"] = info.clone();
        }
        self.threads.insert(id, info);
    }

    pub(super) fn thread_create(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let Some(user) = self.author(conn) else {
            return;
        };
        let channel = p["channel_id"].as_i64().unwrap_or(0);
        let mid = p["message_id"].as_i64().unwrap_or(0);
        if self.find(mid).is_none_or(|(c, _)| c != channel) {
            return self.refuse(conn, id, "NOT_FOUND");
        }
        if let Some((tid, t)) = self.thread_of_starter(mid) {
            if t["owner_id"].as_i64() == Some(user) {
                let ok = json!({"thread": t});
                return self.push(conn, frame("thread_create_ok", ok, None, None, id));
            }
            let err = json!({"code": "THREAD_EXISTS", "message": "exists", "thread_id": tid});
            return self.push(conn, frame("error", err, None, None, id));
        }
        let tid = self.next_thread;
        self.next_thread += 1;
        let name = p["name"].as_str().unwrap_or_default();
        let mut info = rows::thread(tid, channel, mid, user, name);
        if let Some(m) = p["auto_archive_minutes"].as_u64() {
            info["auto_archive_minutes"] = json!(m);
        }
        self.store_thread(info.clone());
        self.follows.insert((user, tid));
        self.push(
            conn,
            frame("thread_create_ok", json!({"thread": info}), None, None, id),
        );
        self.broadcast("thread_changed", json!({"thread": info}), Some(channel));
    }

    pub(super) fn thread_update(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let tid = p["thread_id"].as_i64().unwrap_or(0);
        let Some(mut info) = self.threads.get(&tid).cloned() else {
            return self.refuse(conn, id, "NOT_FOUND");
        };
        for key in ["name", "archived", "locked", "auto_archive_minutes"] {
            if !p[key].is_null() {
                info[key] = p[key].clone();
            }
        }
        if !p["tag_ids"].is_null() {
            info["post"]["tag_ids"] = p["tag_ids"].clone();
        }
        let parent = info["parent_id"].as_i64();
        self.store_thread(info.clone());
        self.push(
            conn,
            frame(
                "thread_update_ok",
                json!({"thread_id": tid}),
                None,
                None,
                id,
            ),
        );
        self.broadcast("thread_changed", json!({"thread": info}), parent);
    }

    pub(super) fn thread_delete(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let tid = p["thread_id"].as_i64().unwrap_or(0);
        let Some(info) = self.threads.remove(&tid) else {
            return self.refuse(conn, id, "NOT_FOUND");
        };
        let parent = info["parent_id"].as_i64().unwrap_or(0);
        if let Some(mid) = info["starter_message_id"].as_i64()
            && let Some(m) = self.messages.get_mut(&parent).and_then(|m| m.get_mut(&mid))
            && let Some(o) = m.as_object_mut()
        {
            o.remove("thread");
        }
        self.broadcast(
            "thread_deleted",
            json!({"channel_id": parent, "thread_id": tid}),
            Some(parent),
        );
    }

    pub(super) fn thread_follow(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let Some(user) = self.author(conn) else {
            return;
        };
        let tid = p["thread_id"].as_i64().unwrap_or(0);
        let Some(info) = self.threads.get(&tid).cloned() else {
            return self.refuse(conn, id, "NOT_FOUND");
        };
        let follow = p["follow"].as_bool().unwrap_or(false);
        if follow {
            self.follows.insert((user, tid));
        } else {
            self.follows.remove(&(user, tid));
        }
        self.push(
            conn,
            frame(
                "thread_follow_ok",
                json!({"thread_id": tid, "following": follow}),
                None,
                None,
                id,
            ),
        );
        let mut update = json!({"thread_id": tid, "following": follow});
        if follow {
            update["thread"] = info;
        }
        let update = frame("thread_follow_update", update, None, None, None);
        self.send_to(&[user], &update);
    }

    /// The open threads `user` follows, for `ready`.
    pub(super) fn followed(&self, user: i64) -> Vec<Value> {
        self.follows
            .iter()
            .filter(|(u, _)| *u == user)
            .filter_map(|(_, t)| Some((*t, self.threads.get(t)?)))
            .filter(|(_, thread)| thread["archived"] != true)
            .map(|(t, thread)| self.counted(Some(user), t, rows::followed(thread)))
            .collect()
    }
}

/// Follows as `(user, thread)`.
pub(super) type Follows = BTreeSet<(i64, i64)>;

impl FakeServer {
    /// Starts a thread on `message` as `owner` did it elsewhere (no frame
    /// reaches anyone). Returns its id.
    pub fn add_thread(&self, message: i64, owner: i64, name: &str) -> i64 {
        let mut st = self.lock();
        let parent = st.find(message).map_or(0, |(c, _)| c);
        let tid = st.next_thread;
        st.next_thread += 1;
        st.store_thread(rows::thread(tid, parent, message, owner, name));
        tid
    }

    /// Deletes `thread` while no connection hears of it.
    pub fn forget_thread(&self, thread: i64) {
        self.lock().threads.remove(&thread);
    }

    /// `user` follows `thread`, done elsewhere before the connection.
    pub fn follow_quietly(&self, user: i64, thread: i64) {
        self.lock().follows.insert((user, thread));
    }

    /// Whether `user` follows `thread`.
    pub fn follows(&self, user: i64, thread: i64) -> bool {
        self.lock().follows.contains(&(user, thread))
    }

    /// Thread `id`, as `GET /api/v1/threads/{id}` writes it.
    pub(super) fn thread_by_id(&self, id: i64) -> Option<Value> {
        self.lock().threads.get(&id).cloned()
    }
}
