//! How long the session waits before it dials again, and what cuts a wait
//! short.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use owncord_core::{ConnectionState, Connector, SessionCommand, VoiceSignal};
use owncord_testserver::MemConnector;
use owncord_transport::Unreached;
use tokio::time::Instant;

use crate::SessionHarness;
use crate::common::{Harness, server};

#[tokio::test(start_paused = true)]
async fn server_busy_waits_at_least_retry_after_and_stays_quiet() {
    let server = server();
    server.script(|s| {
        s.busy = 2;
        s.busy_ms = 3_000;
    });
    let start = Instant::now();
    let mut h = Harness::mem(server);
    let mut saw_busy = false;
    h.until("connected", Duration::from_secs(60), |h| {
        saw_busy |= h.state() == ConnectionState::ServerBusy;
        matches!(h.state(), ConnectionState::Connected { .. })
    })
    .await;
    assert!(saw_busy);
    assert_eq!(h.server.auth_count(), 3);
    let times = h.conn().dial_times();
    for w in times.windows(2) {
        assert!(
            w[1] - w[0] >= Duration::from_millis(3_000),
            "{:?}",
            w[1] - w[0]
        );
    }
    assert!(start.elapsed() >= Duration::from_secs(6));
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn server_restart_redials_after_delay_plus_spread_and_network_up_does_not_shorten() {
    let mut h = Harness::mem(server());
    h.connected().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    while h.voice.try_recv().is_ok() {}
    let notice = Instant::now();
    h.server.restart_notice(5, 2_000);
    h.until("countdown", Duration::from_secs(1), |h| {
        h.restart_at().is_some()
    })
    .await;
    // Everything still works until the drop.
    assert!(matches!(h.state(), ConnectionState::Connected { .. }));
    let left = h.restart_at().unwrap() - Instant::now();
    assert!(left <= Duration::from_secs(5), "{left:?}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    h.server.restart_process(100);
    h.until("restart wait", Duration::from_secs(1), |h| {
        matches!(
            h.state(),
            ConnectionState::Reconnecting {
                can_retry_now: false,
                ..
            }
        )
    })
    .await;
    h.handle.command(SessionCommand::NetworkUp).unwrap();
    h.until("redial", Duration::from_secs(30), |h| h.conn().dials() >= 2)
        .await;
    let redial = *h.conn().dial_times().last().unwrap();
    let after = redial - notice;
    assert!(
        after >= Duration::from_secs(5),
        "redialled {after:?} after the notice"
    );
    assert!(
        after <= Duration::from_millis(7_100),
        "redialled {after:?} after the notice"
    );
    h.connected().await;
    // The voice orchestrator learns that the drop followed an announcement.
    let mut resumed = Vec::new();
    h.until("resumed", Duration::from_secs(5), |h| {
        while let Ok(sig) = h.voice.try_recv() {
            if let VoiceSignal::Resumed { after_restart, .. } = sig {
                resumed.push(after_restart);
            }
        }
        !resumed.is_empty()
    })
    .await;
    assert_eq!(resumed, [true]);
    h.finish().await;
}

/// An announcement ends when it is taken back or when the drop does not
/// come, and one replayed by a resume is not shown at all.
#[tokio::test(start_paused = true)]
async fn an_announced_restart_that_does_not_come_is_forgotten() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.server.restart_notice(5, 0);
    h.until("announced", Duration::from_secs(1), |h| {
        h.restart_at().is_some()
    })
    .await;
    h.server.restart_notice(0, 0);
    h.until("taken back", Duration::from_secs(1), |h| {
        h.restart_at().is_none()
    })
    .await;
    h.server.restart_notice(5, 0);
    h.until("announced again", Duration::from_secs(1), |h| {
        h.restart_at().is_some()
    })
    .await;
    h.until("given up", Duration::from_secs(40), |h| {
        h.restart_at().is_none()
    })
    .await;
    assert!(matches!(h.state(), ConnectionState::Connected { .. }));
    assert_eq!(h.conn().dials(), 1);

    h.conn().fail_next_dials(1);
    h.server.cut_all();
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.server.restart_notice(5, 0);
    h.until("resumed", Duration::from_secs(60), |h| h.auths().len() >= 2)
        .await;
    h.connected().await;
    assert_ne!(h.auths()[1]["payload"]["last_seq"], 0, "a resume");
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(h.restart_at(), None);
        assert!(matches!(h.state(), ConnectionState::Connected { .. }));
    }
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn half_open_socket_is_dropped_after_the_silence_deadline() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let frozen = Instant::now();
    h.server.freeze_all();
    h.until("redial", Duration::from_secs(120), |h| {
        h.conn().dials() >= 2
    })
    .await;
    let waited = *h.conn().dial_times().last().unwrap() - frozen;
    assert!(
        waited >= Duration::from_secs(60),
        "dropped after {waited:?}"
    );
    assert!(
        waited <= Duration::from_secs(66),
        "dropped after {waited:?}"
    );
    h.connected().await;
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_wall_clock_jump_shortens_the_deadline_and_marks_the_dial() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let frozen = Instant::now();
    h.server.freeze_all();
    // A suspend: wall time moves ten minutes, monotonic time does not.
    h.clock.jump(600_000);
    h.until("redial", Duration::from_secs(120), |h| {
        h.conn().dials() >= 2
    })
    .await;
    let waited = *h.conn().dial_times().last().unwrap() - frozen;
    // Next heartbeat (<= 30 s) notices, then the 15 s wake deadline.
    assert!(
        waited <= Duration::from_secs(47),
        "redialled after {waited:?}"
    );
    h.until("auth", Duration::from_secs(10), |h| h.auths().len() >= 2)
        .await;
    assert_eq!(h.auths()[1]["payload"]["wake"], true);
    assert!(h.handle.counters().wake_dials.load(Ordering::SeqCst) >= 1);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn backoff_waits_grow_within_bounds() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    conn.fail_next_dials(6);
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), server.history());
    h.conn = Some(conn);
    h.connected().await;
    let times = h.conn().dial_times();
    assert_eq!(times.len(), 7);
    for (n, w) in times.windows(2).enumerate() {
        let gap = w[1] - w[0];
        let hi = Duration::from_secs((1u64 << n).min(30));
        assert!(gap >= Duration::from_secs(1), "wait {n} was {gap:?}");
        assert!(
            gap <= hi + Duration::from_millis(5),
            "wait {n} was {gap:?}, cap {hi:?}"
        );
    }
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn retry_now_cuts_a_backoff_wait_short() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    conn.fail_next_dials(4);
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), server.history());
    h.conn = Some(conn);
    let mut waiting = None;
    h.until("a long backoff wait", Duration::from_secs(60), |h| {
        if let ConnectionState::Reconnecting {
            failures: 3..,
            retry_at,
            can_retry_now,
            why: Some(Unreached::Down),
        } = h.state()
        {
            waiting = Some((retry_at, can_retry_now, h.conn().dials()));
        }
        waiting.is_some()
    })
    .await;
    let (retry_at, can_retry_now, dials) = waiting.unwrap();
    assert!(can_retry_now);
    let now = Instant::now().into_std();
    assert!(retry_at > now, "the countdown is ahead");
    assert!(retry_at <= now + Duration::from_secs(30), "within the cap");
    h.handle.command(SessionCommand::NetworkUp).unwrap();
    h.until("redial", Duration::from_millis(50), |h| {
        h.conn().dials() > dials
    })
    .await;
    assert!(
        Instant::now().into_std() < retry_at,
        "dialled before the wait ended"
    );
    h.connected().await;
    h.finish().await;
}

/// Coming back to the PC does not sit out a long wait.
#[tokio::test(start_paused = true)]
async fn the_users_return_cuts_a_backoff_wait_short() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    conn.fail_next_dials(4);
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), server.history());
    h.conn = Some(conn);
    let mut waiting = None;
    h.until("a long backoff wait", Duration::from_secs(60), |h| {
        if let ConnectionState::Reconnecting {
            failures: 3..,
            retry_at,
            ..
        } = h.state()
        {
            waiting = Some((retry_at, h.conn().dials()));
        }
        waiting.is_some()
    })
    .await;
    let (retry_at, dials) = waiting.unwrap();
    for away in [false, true] {
        h.handle.command(SessionCommand::Away(away)).unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(h.conn().dials(), dials, "only a return dials");
    }
    h.handle.command(SessionCommand::Away(false)).unwrap();
    h.until("redial", Duration::from_millis(50), |h| {
        h.conn().dials() > dials
    })
    .await;
    assert!(Instant::now().into_std() < retry_at);
    h.connected().await;
    h.finish().await;
}

/// A dial that takes a second.
struct SlowDial(MemConnector);

impl Connector for SlowDial {
    fn connect(
        &self,
    ) -> owncord_core::connection::BoxFuture<
        'static,
        Result<owncord_core::Socket, owncord_transport::TransportError>,
    > {
        let dial = self.0.connect();
        Box::pin(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            dial.await
        })
    }
}

/// The user comes back while a dial that is going to fail runs: the next one
/// does not wait.
#[tokio::test(start_paused = true)]
async fn a_return_during_a_dial_redials_at_once() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    conn.fail_next_dials(10);
    let dial = Arc::new(SlowDial(conn.clone()));
    let mut h = Harness::with(server.clone(), dial, server.history());
    h.conn = Some(conn);
    h.until("the fourth dial", Duration::from_secs(120), |h| {
        h.conn().dials() == 4
    })
    .await;
    for away in [true, false] {
        h.handle.command(SessionCommand::Away(away)).unwrap();
    }
    h.until("the next dial", Duration::from_secs(120), |h| {
        h.conn().dials() == 5
    })
    .await;
    let t = h.conn().dial_times();
    assert!(
        t[4] - t[3] < Duration::from_millis(1_500),
        "{:?}",
        t[4] - t[3]
    );
    h.finish().await;
}

/// A full server names its wait: the session shows it as busy, keeps to the
/// wait and counts no failure, on a first sign-in too.
#[tokio::test(start_paused = true)]
async fn a_full_server_is_busy_and_its_wait_is_kept() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    conn.refuse_next_dial_full(Duration::from_secs(30));
    let dial = Arc::new(conn.clone());
    let history = server.history();
    let mut h = Harness::with_first(server, dial, history, |_| {}, 256, true);
    h.conn = Some(conn);
    h.until("busy", Duration::from_secs(5), |h| {
        h.state() == ConnectionState::ServerBusy
    })
    .await;
    h.handle.command(SessionCommand::NetworkUp).unwrap();
    h.connected().await;
    let t = h.conn().dial_times();
    let wait = t[1] - t[0];
    assert!(
        (30..=36).contains(&wait.as_secs()),
        "waited {wait:?}, and Retry now did not cut it short"
    );
    h.finish().await;
}
