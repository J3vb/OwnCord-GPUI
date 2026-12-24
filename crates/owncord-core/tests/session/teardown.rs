//! Ending a session, and what keeps it running.

use std::sync::Arc;
use std::time::Duration;

use owncord_core::{
    ConnectionState, SessionCommand, TransportConnector, VisiblePanes, VoiceSignal,
};
use owncord_testserver::TlsFake;
use tokio::sync::watch;

use crate::SessionHarness;
use crate::common::{Harness, server};

/// `Close` reaches the task even when the command queue is full, so the
/// session still closes gracefully.
#[tokio::test(start_paused = true)]
async fn finish_closes_gracefully_with_a_full_command_queue() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let session = h.session.take().unwrap();
    session.begin_teardown();
    // The task does not run until this test awaits: fill its queue.
    while h.handle.command(SessionCommand::NetworkUp).is_ok() {}
    let exit = session.finish(Duration::from_secs(2)).await;
    assert!(!exit.aborted, "closed gracefully");
    assert!(matches!(h.state(), ConnectionState::Closed));
}

/// Past the graceful deadline the session aborts and joins its reader and
/// writer before `finish` returns, and still reports what it owes.
#[tokio::test(start_paused = true)]
async fn a_session_past_its_deadline_joins_its_tasks() {
    let mut h = Harness::mem(server());
    h.connected().await;
    assert_eq!(h.conn().open_halves(), 2);
    // The writer hangs: the leave is never written, nor the close frame.
    h.conn().stall_writes(true);
    let (reply, _outcome) = tokio::sync::oneshot::channel();
    h.handle
        .command(SessionCommand::VoiceLeave { reply })
        .unwrap();
    let session = h.session.take().unwrap();
    let exit = session.finish(Duration::from_millis(100)).await;
    assert!(exit.aborted);
    assert!(exit.leave_owed, "reported by the task after the kill");
    assert_eq!(h.conn().open_halves(), 0, "reader and writer were joined");
}

/// The panes sender going away leaves the last panes in effect; the
/// session keeps running (heartbeats still go out).
#[tokio::test(start_paused = true)]
async fn a_closed_panes_watch_does_not_stop_the_session() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let (unused, _) = watch::channel(VisiblePanes::default());
    drop(std::mem::replace(&mut h.panes, unused));
    let pings = h.server.client_frames("ping").len();
    h.until("heartbeats", Duration::from_secs(120), |h| {
        h.server.client_frames("ping").len() >= pings + 2
    })
    .await;
    let m = h.server.post(1, 2, "still live");
    h.window(1, &[m]).await;
    h.finish().await;
}

/// While the session waits for the user to confirm a changed
/// certificate, a resync waiting for room in the voice queue is sent as
/// soon as there is room, with no other command to wake the session.
#[tokio::test]
async fn a_waiting_resync_is_sent_while_paused_for_a_certificate() {
    let fake = TlsFake::start(server()).await.unwrap();
    let (transport, _pins) = fake
        .transport(&owncord_transport::fingerprint_hex(
            b"a different certificate",
        ))
        .unwrap();
    let mut h = Harness::with_opts(
        fake.server.clone(),
        Arc::new(TransportConnector::new(transport)),
        fake.server.history(),
        |_| {},
        1,
    );
    h.until("paused", Duration::from_secs(10), |h| {
        matches!(h.state(), ConnectionState::Paused(_))
    })
    .await;
    // The first fills the queue; the second waits for room.
    h.handle.command(SessionCommand::VoiceResync).unwrap();
    h.handle.command(SessionCommand::VoiceResync).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    for n in 0..2 {
        let sig = tokio::time::timeout(Duration::from_secs(5), h.voice.recv())
            .await
            .unwrap_or_else(|_| panic!("resync {n}"))
            .unwrap();
        assert!(matches!(sig, VoiceSignal::Resync { .. }), "{sig:?}");
    }
    h.finish().await;
}
