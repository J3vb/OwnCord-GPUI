//! Session suite (section 12): `ServerSession` against the scripted fake
//! server. Liveness, backoff, wake and restart timing run in memory under
//! paused tokio time (G-120); one test runs the real TLS transport.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

#[path = "session/again.rs"]
mod again;
#[path = "session/certificate.rs"]
mod certificate;
mod common;
#[path = "session/connection.rs"]
mod connection;
#[path = "session/outbox.rs"]
mod outbox;
#[path = "session/own_status.rs"]
mod own_status;
#[path = "session/panes.rs"]
mod panes;
#[path = "session/server_wide.rs"]
mod server_wide;
#[path = "session/teardown.rs"]
mod teardown;
#[path = "session/voice.rs"]
mod voice;
#[path = "session/waits.rs"]
mod waits;
#[path = "session/windows.rs"]
mod windows;

use std::sync::Arc;
use std::time::Duration;

use owncord_core::{ConnectionState, Connector, HistorySource, VisiblePanes, WindowKey};
use owncord_testserver::{FakeServer, MemConnector};
use serde_json::Value;
use tokio::time::Instant;

use common::{Harness, ch, panes};

/// The ways the session suite starts a session, and what it reads of one.
trait SessionHarness {
    fn mem(server: FakeServer) -> Self;
    fn with(
        server: FakeServer,
        connector: Arc<dyn Connector>,
        history: Arc<dyn HistorySource>,
    ) -> Self;
    fn mem_opts(
        server: FakeServer,
        panes: impl FnOnce(&mut VisiblePanes),
        voice_cap: usize,
    ) -> Self;
    fn with_opts(
        server: FakeServer,
        connector: Arc<dyn Connector>,
        history: Arc<dyn HistorySource>,
        edit_panes: impl FnOnce(&mut VisiblePanes),
        voice_cap: usize,
    ) -> Self;
    fn with_first(
        server: FakeServer,
        connector: Arc<dyn Connector>,
        history: Arc<dyn HistorySource>,
        edit_panes: impl FnOnce(&mut VisiblePanes),
        voice_cap: usize,
        first: bool,
    ) -> Self;
    fn ids(&mut self, channel: i64) -> Vec<i64>;
    fn restart_at(&self) -> Option<Instant>;
    async fn until(&mut self, what: &str, limit: Duration, f: impl FnMut(&mut Self) -> bool);
    async fn connected(&mut self);
    async fn window(&mut self, channel: i64, expect: &[i64]);
    fn auths(&self) -> Vec<Value>;
}

impl SessionHarness for Harness {
    fn mem(server: FakeServer) -> Self {
        let conn = MemConnector::new(server.clone());
        let mut h = Self::with(server.clone(), Arc::new(conn.clone()), server.history());
        h.conn = Some(conn);
        h
    }

    fn with(
        server: FakeServer,
        connector: Arc<dyn Connector>,
        history: Arc<dyn HistorySource>,
    ) -> Self {
        Self::with_opts(server, connector, history, |_| {}, 256)
    }

    /// In memory, with the initial panes changed by `panes` and a voice
    /// queue of `voice_cap`.
    fn mem_opts(
        server: FakeServer,
        panes: impl FnOnce(&mut VisiblePanes),
        voice_cap: usize,
    ) -> Self {
        let conn = MemConnector::new(server.clone());
        let history = server.history();
        let mut h = Self::with_opts(server, Arc::new(conn.clone()), history, panes, voice_cap);
        h.conn = Some(conn);
        h
    }

    fn with_opts(
        server: FakeServer,
        connector: Arc<dyn Connector>,
        history: Arc<dyn HistorySource>,
        edit_panes: impl FnOnce(&mut VisiblePanes),
        voice_cap: usize,
    ) -> Self {
        Self::with_first(server, connector, history, edit_panes, voice_cap, false)
    }

    /// `first`: the first sign-in, which gives up at its deadline.
    fn with_first(
        server: FakeServer,
        connector: Arc<dyn Connector>,
        history: Arc<dyn HistorySource>,
        edit_panes: impl FnOnce(&mut VisiblePanes),
        voice_cap: usize,
        first: bool,
    ) -> Self {
        let mut initial = panes();
        edit_panes(&mut initial);
        Harness::spawn(server, initial, voice_cap, |p| {
            p.connector = connector;
            p.history = history;
            p.first_sign_in = first;
        })
    }

    fn ids(&mut self, channel: i64) -> Vec<i64> {
        self.pump();
        self.view.server_ids(WindowKey(ch(channel)))
    }

    /// When an announced restart drops the connection.
    fn restart_at(&self) -> Option<Instant> {
        match self.state() {
            ConnectionState::Connected { restart_at, .. } => restart_at.map(Instant::from_std),
            _ => None,
        }
    }

    async fn until(&mut self, what: &str, limit: Duration, f: impl FnMut(&mut Self) -> bool) {
        self.wait(what, limit, f).await;
    }

    async fn connected(&mut self) {
        self.until("connected", Duration::from_secs(120), |h| {
            matches!(h.state(), ConnectionState::Connected { .. })
        })
        .await;
    }

    async fn window(&mut self, channel: i64, expect: &[i64]) {
        let want = expect.to_vec();
        self.until("window rows", Duration::from_secs(120), |h| {
            h.ids(channel) == want
        })
        .await;
    }

    fn auths(&self) -> Vec<Value> {
        self.server.client_frames("auth")
    }
}

fn assert_strictly_increasing(ids: &[i64]) {
    assert!(
        ids.windows(2).all(|w| w[0] < w[1]),
        "rows out of order or duplicated: {ids:?}"
    );
}
