//! A device of an account that a test drives directly, without a socket.

use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::{CONN_QUEUE, Conn, FakeServer, Out};

impl FakeServer {
    /// A device of the same account that the test drives directly (the
    /// "other client" of edge case 2). It is authenticated at once.
    pub fn virtual_device(&self, token: &str) -> VirtualDevice {
        let (tx, rx) = mpsc::channel(CONN_QUEUE);
        let mut st = self.lock();
        let account = st.accounts.get(token).cloned();
        let id = st.next_conn;
        st.next_conn += 1;
        st.conns.insert(
            id,
            Conn {
                tx,
                account,
                token: Some(token.to_owned()),
                status: "online".to_owned(),
                focus: None,
                cseq: 0,
                call: None,
                cut_after: None,
                gap: false,
            },
        );
        drop(st);
        self.touched();
        VirtualDevice {
            server: self.clone(),
            id,
            rx,
        }
    }
}

/// A device the test drives directly.
#[derive(Debug)]
pub struct VirtualDevice {
    server: FakeServer,
    id: u64,
    rx: mpsc::Receiver<Out>,
}

impl VirtualDevice {
    /// Sends a client frame as this device.
    pub fn send(&self, kind: &str, payload: Value) {
        let f =
            json!({"type": kind, "payload": payload, "id": "00000000-0000-4000-8000-000000000001"});
        self.server.on_client(self.id, &f.to_string());
    }

    /// Frames received so far (non-blocking), parsed.
    pub fn received(&mut self) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok(o) = self.rx.try_recv() {
            if let Out::Text(t) = o
                && let Ok(v) = serde_json::from_str(&t)
            {
                out.push(v);
            }
        }
        out
    }

    /// The call this device holds, per the server.
    pub fn call(&self) -> Option<i64> {
        self.server.call_of(self.id)
    }
}
