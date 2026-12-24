//! What goes wrong with the connections when a test says so: restarts, cuts,
//! closes, a lost frame and half-open sockets.

use super::{FakeServer, Out};

impl FakeServer {
    /// The server process restarts: every connection drops, the replay ring
    /// and voice state are gone, and the seq counter starts at `seq`.
    pub fn restart_process(&self, seq: u64) {
        let mut st = self.lock();
        st.ring.clear();
        st.seq = seq;
        st.replays_from = seq + 1;
        for c in st.conns.values_mut() {
            let _ = c.tx.try_send(Out::Cut);
        }
        st.conns.clear();
        drop(st);
        self.touched();
    }

    /// Drops every connection without a close frame (a network cut).
    pub fn cut_all(&self) {
        let mut st = self.lock();
        for c in st.conns.values() {
            let _ = c.tx.try_send(Out::Cut);
        }
        st.conns.clear();
        drop(st);
        self.touched();
    }

    /// Closes every connection with `code`.
    pub fn close_all(&self, code: u16) {
        let mut st = self.lock();
        for c in st.conns.values() {
            let _ = c.tx.try_send(Out::Close(code));
        }
        st.conns.clear();
        drop(st);
        self.touched();
    }

    /// Drops the connections of one device token without a close frame.
    pub fn cut_token(&self, token: &str) {
        let mut st = self.lock();
        let ids: Vec<u64> = st
            .conns
            .iter()
            .filter(|(_, c)| c.token.as_deref() == Some(token))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if let Some(c) = st.conns.remove(&id) {
                let _ = c.tx.try_send(Out::Cut);
            }
        }
        drop(st);
        self.touched();
    }

    /// The connections of one device token miss a frame: the next sequenced
    /// one skips a `cseq` value, and the next resume gets the full `ready`.
    pub fn lose_frame(&self, token: &str) {
        let mut st = self.lock();
        for c in st.conns.values_mut() {
            c.gap |= c.token.as_deref() == Some(token);
        }
    }

    /// Every connection stops reading and writing but stays open
    /// (half-open, as after a NAT drop or a suspend).
    pub fn freeze_all(&self) {
        let st = self.lock();
        for c in st.conns.values() {
            let _ = c.tx.try_send(Out::Freeze);
        }
        drop(st);
        self.touched();
    }
}
