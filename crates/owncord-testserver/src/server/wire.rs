//! Frames going out: how one is written, checked against the real server's
//! shapes, sequenced, kept in the replay ring and queued to a connection.

use serde_json::{Value, json};

use super::{Out, RING, State};
use crate::shape::Shapes;

pub(super) fn frame(
    kind: &str,
    payload: Value,
    seq: Option<u64>,
    cseq: Option<u64>,
    id: Option<&str>,
) -> String {
    let mut f = json!({ "type": kind, "payload": payload });
    if let Some(s) = seq {
        f["seq"] = json!(s);
    }
    if let Some(c) = cseq {
        f["cseq"] = json!(c);
    }
    if let Some(i) = id {
        f["id"] = json!(i);
    }
    f.to_string()
}

/// `payload` with the keys of `patch` replaced.
pub(super) fn patched(mut payload: Value, patch: Option<Value>) -> Value {
    if let Some(Value::Object(patch)) = patch {
        for (k, v) in patch {
            payload[k] = v;
        }
    }
    payload
}

/// Panics on a frame in a shape the real server does not send.
pub(super) fn check(kind: &str, payload: &Value) {
    let foreign = Shapes::foreign(kind, payload);
    assert!(
        foreign.is_empty(),
        "the real server does not send this {kind}: {foreign:?}"
    );
}

/// [`check`] for the text of a whole frame. Text that is no frame at all
/// is wrong on purpose.
pub(super) fn check_text(text: &str) {
    if let Ok(f) = serde_json::from_str::<Value>(text)
        && let Some(kind) = f["type"].as_str()
    {
        check(kind, &f["payload"]);
    }
}

impl State {
    pub(super) fn push(&mut self, conn: u64, text: String) {
        check_text(&text);
        self.send_text(conn, text);
    }

    pub(super) fn push_patched(&mut self, conn: u64, text: String, wrong_on_purpose: bool) {
        if wrong_on_purpose {
            self.send_text(conn, text);
        } else {
            self.push(conn, text);
        }
    }

    pub(super) fn send_text(&mut self, conn: u64, text: String) {
        let Some(c) = self.conns.get_mut(&conn) else {
            return;
        };
        if c.tx.try_send(Out::Text(text)).is_err() {
            let _ = c.tx.try_send(Out::Cut);
            return;
        }
        if let Some(n) = c.cut_after.as_mut() {
            *n = n.saturating_sub(1);
            if *n == 0 {
                let _ = c.tx.try_send(Out::Cut);
                c.cut_after = None;
                self.conns.remove(&conn);
            }
        }
    }

    pub(super) fn push_seq(&mut self, conn: u64, seq: u64, kind: &str, payload: &Value) {
        let Some(c) = self.conns.get_mut(&conn) else {
            return;
        };
        let gap = std::mem::take(&mut c.gap);
        if gap {
            // A frame the server could not deliver: the next resume of this
            // connection takes the full `ready` (protocol.md "Delivery
            // guarantee").
            self.script.force_full = true;
        }
        c.cseq += if gap { 2 } else { 1 };
        let cseq = c.cseq;
        self.send_text(
            conn,
            frame(kind, payload.clone(), Some(seq), Some(cseq), None),
        );
    }

    /// Sequences, stores and sends a frame; `channel` limits live delivery
    /// to connections focused on it, unless it is a DM.
    pub(super) fn broadcast(&mut self, kind: &str, payload: Value, channel: Option<i64>) {
        check(kind, &payload);
        let focused = channel.filter(|c| !self.is_dm(*c));
        self.store_and_send(kind, payload, focused);
    }

    pub(super) fn store_and_send(&mut self, kind: &str, payload: Value, channel: Option<i64>) {
        self.seq += 1;
        let seq = self.seq;
        if self.ring.len() >= RING {
            self.ring.pop_front();
        }
        self.ring.push_back((seq, kind.to_owned(), payload.clone()));
        let targets: Vec<u64> = self
            .conns
            .iter()
            .filter(|(_, c)| c.account.is_some() && (channel.is_none() || c.focus == channel))
            .map(|(id, _)| *id)
            .collect();
        for id in targets {
            self.push_seq(id, seq, kind, &payload);
        }
    }
}
