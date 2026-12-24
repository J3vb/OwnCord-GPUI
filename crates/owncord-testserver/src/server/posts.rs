//! New messages: stored, sent to who has the channel open (in a DM: to
//! everyone in it) and hinted at to the others.

use serde_json::Value;

use super::{FakeServer, State, rows};

impl State {
    /// Stores a message; its author has read the channel up to it.
    pub(super) fn store_message(&mut self, message: Value) {
        let of = |v: &Value| v.as_i64().unwrap_or(0);
        let (id, channel) = (of(&message["id"]), of(&message["channel_id"]));
        self.reads.written(channel, id, of(&message["user"]["id"]));
        self.messages
            .entry(channel)
            .or_default()
            .insert(id, message);
    }

    /// Sends a stored message out, as `message` says it.
    pub(super) fn send_message(&mut self, message: Value) {
        let of = |v: &Value| v.as_i64().unwrap_or(0);
        let (id, channel) = (of(&message["id"]), of(&message["channel_id"]));
        let author = of(&message["user"]["id"]);
        self.broadcast("chat_message", message, Some(channel));
        if !self.is_dm(channel) {
            self.hint(channel, id, author);
        }
    }

    fn written_by(&mut self, channel: i64, author: i64, text: &str) -> Value {
        let id = self.next_msg;
        self.next_msg += 1;
        let message = rows::message(id, channel, author, &format!("user{author}"), text);
        self.store_message(message.clone());
        message
    }
}

impl FakeServer {
    /// Another user posts in `channel`, which may be a DM or a thread;
    /// returns the message id.
    pub fn post(&self, channel: i64, author: i64, text: &str) -> i64 {
        let mut st = self.lock();
        let message = st.written_by(channel, author, text);
        let id = message["id"].as_i64().unwrap_or(0);
        st.send_message(message);
        drop(st);
        self.touched();
        id
    }

    /// Another user's message that no connection hears of: only a read of
    /// the channel returns it.
    pub fn post_unheard(&self, channel: i64, author: i64, text: &str) -> i64 {
        let message = self.lock().written_by(channel, author, text);
        self.touched();
        message["id"].as_i64().unwrap_or(0)
    }
}
