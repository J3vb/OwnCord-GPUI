//! What a test reads back: the frames clients sent, the server's seq and
//! stored ids, and waiting until something holds.

use std::time::Duration;

use serde_json::Value;

use super::FakeServer;

impl FakeServer {
    /// Authenticated connections.
    pub fn authed(&self) -> usize {
        self.lock()
            .conns
            .values()
            .filter(|c| c.account.is_some())
            .count()
    }

    /// `auth` frames received so far.
    pub fn auth_count(&self) -> u64 {
        self.lock().auths
    }

    /// Every client frame of type `kind`, in arrival order.
    pub fn client_frames(&self, kind: &str) -> Vec<Value> {
        self.lock()
            .log
            .iter()
            .filter(|(_, f)| f["type"] == kind)
            .map(|(_, f)| f.clone())
            .collect()
    }

    /// Client frames of type `kind` sent with device token `token`.
    pub fn client_frames_of(&self, token: &str, kind: &str) -> Vec<Value> {
        self.lock()
            .log
            .iter()
            .filter(|(t, f)| t.as_deref() == Some(token) && f["type"] == kind)
            .map(|(_, f)| f.clone())
            .collect()
    }

    /// Client frames of any of `kinds` sent with device token `token`, in
    /// arrival order.
    pub fn client_frames_of_any(&self, token: &str, kinds: &[&str]) -> Vec<Value> {
        self.lock()
            .log
            .iter()
            .filter(|(t, f)| t.as_deref() == Some(token) && kinds.iter().any(|k| f["type"] == *k))
            .map(|(_, f)| f.clone())
            .collect()
    }

    /// The server's current seq.
    pub fn seq(&self) -> u64 {
        self.lock().seq
    }

    /// Stored message ids of `channel`, ascending.
    pub fn message_ids(&self, channel: i64) -> Vec<i64> {
        self.lock()
            .messages
            .get(&channel)
            .map(|m| m.keys().copied().collect())
            .unwrap_or_default()
    }

    /// Waits until `pred` holds (re-checked on every server change and at
    /// least every 10 ms of tokio time).
    pub async fn wait_until(&self, mut pred: impl FnMut(&FakeServer) -> bool) {
        loop {
            let notified = self.inner.changed.notified();
            if pred(self) {
                return;
            }
            let _ = tokio::time::timeout(Duration::from_millis(10), notified).await;
        }
    }
}
