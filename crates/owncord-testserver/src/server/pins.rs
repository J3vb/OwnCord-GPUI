//! Sidebar pins as the server keeps them (protocol.md "sidebar_pin"): one
//! ordered list per user, oldest pin first, with a rev that rises with
//! every real change.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{FakeServer, Out, State, frame};

/// Most pins one user may keep.
const MAX_PINS: usize = 50;

/// The pin lists by user. A server without them ignores `sidebar_pin`.
#[derive(Debug, Default)]
pub(super) struct Pins {
    supported: bool,
    /// Store the next change, then drop the connection before the answer.
    lose_answer: bool,
    lists: BTreeMap<i64, (Vec<i64>, u64)>,
}

impl State {
    pub(super) fn sidebar_pin(&mut self, conn: u64, p: &Value, id: Option<&str>) {
        let Some(user) = self.author(conn).filter(|_| self.pins.supported) else {
            return;
        };
        let channel = p["channel_id"].as_i64().unwrap_or(0);
        let pinned = p["pinned"].as_bool().unwrap_or(false);
        let known = self
            .channels
            .iter()
            .any(|c| c["id"].as_i64() == Some(channel))
            || self.dms.contains_key(&channel);
        let (list, _) = self.pins.lists.entry(user).or_default();
        let held = list.contains(&channel);
        if pinned && !known {
            return self.refuse(conn, id, "NOT_FOUND");
        }
        if pinned && !held && list.len() >= MAX_PINS {
            return self.refuse(conn, id, "BAD_REQUEST");
        }
        self.store_pin(user, channel, pinned);
        if std::mem::take(&mut self.pins.lose_answer) {
            if let Some(c) = self.conns.remove(&conn) {
                let _ = c.tx.try_send(Out::Cut);
            }
            return;
        }
        let list = self.pins_of(user);
        let mut ok = list.clone();
        ok["channel_id"] = json!(channel);
        ok["pinned"] = json!(pinned);
        self.push(conn, frame("sidebar_pin_ok", ok, None, None, id));
        if held != pinned {
            let update = frame("sidebar_pins_update", list, None, None, None);
            self.send_to(&[user], &update);
        }
    }

    fn store_pin(&mut self, user: i64, channel: i64, pinned: bool) {
        let (list, rev) = self.pins.lists.entry(user).or_default();
        if list.contains(&channel) == pinned {
            return;
        }
        if pinned {
            list.push(channel);
        } else {
            list.retain(|c| *c != channel);
        }
        *rev += 1;
    }

    fn pins_of(&self, user: i64) -> Value {
        let (list, rev) = self.pins.lists.get(&user).cloned().unwrap_or_default();
        json!({"channel_ids": list, "rev": rev})
    }

    /// Adds the capability and `user`'s list to a `ready`.
    pub(super) fn ready_pins(&self, user: i64, ready: &mut Value) {
        ready["capabilities"]["sidebar_pins"] = json!(self.pins.supported);
        if self.pins.supported {
            ready["sidebar_pins"] = self.pins_of(user);
        }
    }

    /// The current list once after a resume (nothing if never pinned).
    pub(super) fn resumed_pins(&mut self, conn: u64) {
        let Some(user) = self.author(conn) else {
            return;
        };
        if self.pins.lists.contains_key(&user) {
            let list = self.pins_of(user);
            self.push(conn, frame("sidebar_pins_update", list, None, None, None));
        }
    }
}

impl FakeServer {
    /// The server keeps sidebar pins from now on (the next `ready` says
    /// so); `user` starts with `pinned`, oldest first.
    pub fn keep_sidebar_pins(&self, user: i64, pinned: &[i64]) {
        let mut st = self.lock();
        st.pins.supported = true;
        for channel in pinned {
            st.store_pin(user, *channel, true);
        }
    }

    /// The next `sidebar_pin` is stored, then its connection drops before
    /// the answer.
    pub fn lose_next_pin_answer(&self) {
        self.lock().pins.lose_answer = true;
    }
}
