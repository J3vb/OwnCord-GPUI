//! What a session does when the computer wakes up, in memory under paused
//! tokio time: the time of day jumps while the timers stand still.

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

use std::sync::Arc;
use std::time::Duration;

use owncord_core::connection::BoxFuture;
use owncord_core::{ConnectionState, Connector, SessionCommand, Socket, VisiblePanes, VoiceSignal};
use owncord_testserver::MemConnector;
use owncord_transport::TransportError;
use tokio::time::Instant;

use common::{Harness, server};

const NIGHT: Duration = Duration::from_secs(8 * 3600);
const SOON: Duration = Duration::from_millis(100);

/// Dials like `inner`; the first `stuck` dials never end.
struct Stuck {
    inner: MemConnector,
    stuck: usize,
}

impl Connector for Stuck {
    fn connect(&self) -> BoxFuture<'static, Result<Socket, TransportError>> {
        let dial = self.inner.connect();
        let stuck = self.inner.dials() <= self.stuck;
        Box::pin(async move {
            if stuck {
                std::future::pending::<()>().await;
            }
            dial.await
        })
    }
}

trait Sleeper {
    /// The first `stuck` dials never end, and `prepare` sees the connection
    /// before the session does.
    fn new(stuck: usize, prepare: impl FnOnce(&MemConnector)) -> Self;
    async fn connected() -> Self;
    /// The server hears nothing for `asleep` and forgets the connection.
    fn sleep(&self, asleep: Duration);
    fn tell(&self, asleep: Duration);
}

impl Sleeper for Harness {
    fn new(stuck: usize, prepare: impl FnOnce(&MemConnector)) -> Self {
        let server = server();
        let conn = MemConnector::new(server.clone());
        prepare(&conn);
        let inner = conn.clone();
        let mut h = Harness::spawn(server, VisiblePanes::default(), 64, |p| {
            p.connector = Arc::new(Stuck { inner, stuck });
        });
        h.conn = Some(conn);
        h
    }

    async fn connected() -> Self {
        let mut h = Self::new(0, |_| {});
        h.wait("connected", SOON, |h| h.is_connected()).await;
        h
    }

    fn sleep(&self, asleep: Duration) {
        self.server.freeze_all();
        self.clock.jump(u64::try_from(asleep.as_millis()).unwrap());
    }

    fn tell(&self, asleep: Duration) {
        self.handle
            .command(SessionCommand::Woke { asleep })
            .unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn after_a_long_sleep_the_session_dials_at_once() {
    let mut h = Harness::connected().await;
    h.sleep(NIGHT);
    h.tell(NIGHT);
    h.wait("the redial", SOON, |h| h.conn().dials() == 2).await;
    h.wait("back", SOON, |h| h.is_connected()).await;
    let auths = h.server.client_frames("auth");
    assert_eq!(auths[1]["payload"]["wake"], true);
    // The new connection stays, also when the next heartbeat comes.
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(h.conn().dials(), 2);
    h.finish().await;
}

/// The server said that it restarts, then the computer slept: a call joins
/// again, as after a restart seen awake.
#[tokio::test(start_paused = true)]
async fn a_restart_announced_before_the_sleep_is_not_forgotten() {
    let mut h = Harness::connected().await;
    h.server.restart_notice(30, 0);
    h.wait("the countdown", SOON, |h| {
        let ConnectionState::Connected { restart_at, .. } = h.state() else {
            return false;
        };
        restart_at.is_some()
    })
    .await;
    // Those of the first connection.
    while h.voice.try_recv().is_ok() {}
    h.sleep(NIGHT);
    h.tell(NIGHT);
    let resumed = async {
        loop {
            if let Some(VoiceSignal::Resumed { after_restart, .. }) = h.voice.recv().await {
                return after_restart;
            }
        }
    };
    let after_restart = tokio::time::timeout(Duration::from_secs(5), resumed).await;
    assert!(after_restart.unwrap());
    assert_eq!(h.conn().dials(), 2, "dialled at once");
    h.finish().await;
}

/// The network is not up yet at the wake: it is tried every second, also
/// after many failures before the sleep.
#[tokio::test(start_paused = true)]
async fn dials_that_fail_after_a_wake_are_tried_again_soon() {
    let mut h = Harness::new(0, |conn| conn.fail_next_dials(12));
    let long_wait = |h: &mut Harness| {
        matches!(
            h.state(),
            ConnectionState::Reconnecting { failures: 6.., .. }
        )
    };
    h.wait("a long wait", Duration::from_secs(120), long_wait)
        .await;
    let before = h.conn().dials();
    h.sleep(NIGHT);
    let woke = Instant::now();
    h.tell(NIGHT);
    h.wait("back", Duration::from_secs(20), |h| h.is_connected())
        .await;
    let dials = h.conn().dial_times().split_off(before);
    assert_eq!(dials.len(), 13 - before);
    assert!(dials[0] - woke < SOON);
    for pair in dials.windows(2) {
        let wait = pair[1] - pair[0];
        assert!(wait <= Duration::from_millis(1_050), "waited {wait:?}");
    }
    h.finish().await;
}

/// After a short sleep the server may still have the connection: it is
/// kept when it answers, and given up after the short deadline when not.
#[tokio::test(start_paused = true)]
async fn after_a_short_sleep_the_connection_is_asked() {
    let mut h = Harness::connected().await;
    let nap = Duration::from_secs(20);
    h.clock.jump(20_000);
    let pings = h.server.client_frames("ping").len();
    h.tell(nap);
    h.wait("the ping", SOON, |h| {
        h.server.client_frames("ping").len() > pings
    })
    .await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(h.conn().dials(), 1, "it answered");
    h.sleep(nap);
    h.tell(nap);
    h.wait("the redial", Duration::from_secs(18), |h| {
        h.conn().dials() == 2
    })
    .await;
    h.finish().await;
}

/// The news of the sleep comes late, when the session already has a new
/// connection: that one stays.
#[tokio::test(start_paused = true)]
async fn a_connection_made_after_the_wake_stays() {
    let mut h = Harness::connected().await;
    h.clock.jump(u64::try_from(NIGHT.as_millis()).unwrap());
    h.server.cut_all();
    h.wait("the redial", Duration::from_secs(3), |h| {
        h.conn().dials() == 2 && h.is_connected()
    })
    .await;
    h.tell(NIGHT);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(h.conn().dials(), 2);
    assert!(h.is_connected());
    h.finish().await;
}

/// A dial that hung when the computer went to sleep is not waited for.
#[tokio::test(start_paused = true)]
async fn a_dial_from_before_the_sleep_is_given_up() {
    let mut h = Harness::new(1, |_| {});
    h.wait("the dial", SOON, |h| h.conn().dials() == 1).await;
    h.sleep(NIGHT);
    h.tell(NIGHT);
    h.wait("back", SOON, |h| h.is_connected()).await;
    h.finish().await;
}

/// The wait a full server named is over when the sleep was longer, and kept
/// when it was shorter.
#[tokio::test(start_paused = true)]
async fn a_full_servers_wait_ends_with_a_longer_sleep() {
    for (asleep, over) in [(NIGHT, true), (Duration::from_secs(20), false)] {
        let full = Duration::from_secs(50);
        let mut h = Harness::new(0, |conn| conn.refuse_next_dial_full(full));
        h.wait("busy", SOON, |h| h.state() == ConnectionState::ServerBusy)
            .await;
        h.sleep(asleep);
        h.tell(asleep);
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(h.conn().dials() == 2, over, "asleep for {asleep:?}");
        h.finish().await;
    }
}
