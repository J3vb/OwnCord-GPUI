//! A server that shows another certificate than the pinned one pauses its
//! session (TLS-5), and the session goes on by itself once the pinned one is
//! back.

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

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_core::connection::BoxFuture;
use owncord_core::{ConnectionState, Connector, SessionCommand, Socket};
use owncord_testserver::MemConnector;
use owncord_transport::TransportError;
use owncord_transport::test_support::pending_cert;
use tokio::time::{Instant, sleep};

use common::{Harness, panes, server};

/// Dials the server, unless another certificate stands in between.
#[derive(Clone)]
struct Gate {
    mem: MemConnector,
    strange: Arc<Mutex<Option<String>>>,
    dials: Arc<Mutex<u32>>,
}

impl Gate {
    fn show(&self, fingerprint: Option<&str>) {
        *self.strange.lock().unwrap() = fingerprint.map(str::to_owned);
    }

    fn dials(&self) -> u32 {
        *self.dials.lock().unwrap()
    }
}

impl Connector for Gate {
    fn connect(&self) -> BoxFuture<'static, Result<Socket, TransportError>> {
        *self.dials.lock().unwrap() += 1;
        match self.strange.lock().unwrap().as_deref() {
            Some(shown) => {
                let pending = pending_cert("chat.example:8443", shown, Some("aa"));
                Box::pin(async move { Err(TransportError::PinRejected(pending)) })
            }
            None => self.mem.connect(),
        }
    }
}

/// A session whose first dial met the certificate `bb`.
async fn paused() -> (Harness, Gate) {
    let server = server();
    let gate = Gate {
        mem: MemConnector::new(server.clone()),
        strange: Arc::default(),
        dials: Arc::default(),
    };
    gate.show(Some("bb"));
    let connector = Arc::new(gate.clone());
    let mut h = Harness::spawn(server, panes(), 64, |p| p.connector = connector);
    asked_about(&mut h, "bb").await;
    (h, gate)
}

/// Waits until the user is asked about `fingerprint`.
async fn asked_about(h: &mut Harness, fingerprint: &str) {
    h.wait(
        "the question",
        Duration::from_secs(300),
        |h| matches!(h.state(), ConnectionState::Paused(p) if p.fingerprint() == fingerprint),
    )
    .await;
}

async fn connected(h: &mut Harness) {
    let limit = Duration::from_secs(300);
    h.wait("connected", limit, |h| h.is_connected()).await;
}

#[tokio::test(start_paused = true)]
async fn the_pinned_certificate_that_is_back_ends_the_pause_by_itself() {
    let (mut h, gate) = paused().await;
    gate.show(None);
    let from = Instant::now();
    connected(&mut h).await;
    assert!(from.elapsed() >= Duration::from_secs(50));
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_network_that_is_back_ends_the_pause_at_once() {
    let (mut h, gate) = paused().await;
    gate.show(None);
    let from = Instant::now();
    h.handle.command(SessionCommand::NetworkUp).unwrap();
    connected(&mut h).await;
    assert!(from.elapsed() < Duration::from_secs(1));
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn the_question_stays_as_it_is_while_the_certificate_stays() {
    let (mut h, gate) = paused().await;
    let mut state = h.handle.state();
    state.mark_unchanged();
    sleep(Duration::from_secs(150)).await;
    assert_eq!(gate.dials(), 3, "it looked twice");
    assert!(
        !state.has_changed().unwrap(),
        "looking does not close the question"
    );

    gate.show(Some("cc"));
    asked_about(&mut h, "cc").await;

    gate.show(None);
    h.handle.command(SessionCommand::ResumeAfterCert).unwrap();
    connected(&mut h).await;
    h.finish().await;
}
