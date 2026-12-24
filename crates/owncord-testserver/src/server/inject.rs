//! What a test makes the server say or change: a restart notice, raw and
//! broadcast frames, a choice made on another device.

use serde_json::{Value, json};

use super::FakeServer;
use super::wire::check_text;

impl FakeServer {
    /// Broadcasts `server_restart`.
    pub fn restart_notice(&self, delay_seconds: u32, spread_ms: u32) {
        let mut st = self.lock();
        st.broadcast(
            "server_restart",
            json!({"reason": "update", "delay_seconds": delay_seconds, "reconnect_spread_ms": spread_ms}),
            None,
        );
        drop(st);
        self.touched();
    }

    /// Sends raw text to the connections of one device token.
    ///
    /// # Panics
    ///
    /// When it is a frame in a shape the real server does not send.
    pub fn inject_to(&self, token: &str, text: &str) {
        check_text(text);
        self.inject_wrong_to(token, text);
    }

    /// [`FakeServer::inject_to`] for a frame that is wrong on purpose.
    pub fn inject_wrong_to(&self, token: &str, text: &str) {
        let mut st = self.lock();
        let ids: Vec<u64> = st
            .conns
            .iter()
            .filter(|(_, c)| c.account.is_some() && c.token.as_deref() == Some(token))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            st.send_text(id, text.to_owned());
        }
        drop(st);
        self.touched();
    }

    /// `user` chose `status` on another device.
    pub fn choose_status(&self, user: i64, status: &str) {
        self.lock().set_status(user, None, status, None);
        self.touched();
    }

    /// Spends `user`'s `presence_update` budget, as another of their
    /// clients would.
    pub fn spend_presence_budget(&self, user: i64) {
        self.lock()
            .presence_at
            .insert(user, tokio::time::Instant::now());
    }

    /// Sends raw text to every authenticated connection.
    ///
    /// # Panics
    ///
    /// When it is a frame in a shape the real server does not send.
    pub fn inject(&self, text: &str) {
        check_text(text);
        self.inject_wrong(text);
    }

    /// [`FakeServer::inject`] for a frame that is wrong on purpose.
    pub fn inject_wrong(&self, text: &str) {
        let mut st = self.lock();
        let ids: Vec<u64> = st
            .conns
            .iter()
            .filter(|(_, c)| c.account.is_some())
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            st.send_text(id, text.to_owned());
        }
        drop(st);
        self.touched();
    }

    /// Broadcasts a sequenced frame of any type to every authenticated
    /// connection (stored in the ring).
    ///
    /// # Panics
    ///
    /// When the payload is in a shape the real server does not send.
    pub fn broadcast(&self, kind: &str, payload: Value) {
        self.lock().broadcast(kind, payload, None);
        self.touched();
    }

    /// [`FakeServer::broadcast`] for a payload that is wrong on purpose.
    pub fn broadcast_wrong(&self, kind: &str, payload: Value) {
        self.lock().store_and_send(kind, payload, None);
        self.touched();
    }

    /// Changes fields of a channel, as the next `ready` lists it.
    pub fn patch_channel(&self, channel: i64, patch: &Value) {
        let mut st = self.lock();
        let row = st.channels.iter_mut().find(|c| c["id"] == channel);
        if let (Some(row), Some(patch)) = (row, patch.as_object()) {
            for (k, v) in patch {
                row[k] = v.clone();
            }
        }
    }
}
