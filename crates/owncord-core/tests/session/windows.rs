//! The message windows read over REST: revalidation, gaps and retries.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use owncord_core::{HistoryEdge, HistorySource, SessionCommand, VisiblePanes, WindowKey};
use owncord_proto::ChannelId;
use owncord_testserver::MemConnector;
use serde_json::json;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::SessionHarness;
use crate::common::{Harness, ch, server};

const DM: i64 = 50;

/// A DM open before the first connection is fetched once signed in.
#[tokio::test(start_paused = true)]
async fn a_dm_open_at_sign_in_is_fetched() {
    let server = server();
    let a = server.post(DM, 2, "earlier");
    let b = server.post(DM, 2, "later");
    let mut h = Harness::mem_opts(server, |p| p.open_dm = Some(ch(DM)), 256);
    h.connected().await;
    h.window(DM, &[a, b]).await;
    h.finish().await;
}

/// An open DM is fetched again after a full resync: nothing was replayed,
/// so messages sent while the socket was down come from history.
#[tokio::test(start_paused = true)]
async fn an_open_dm_is_refetched_after_a_full_resync() {
    let server = server();
    let a = server.post(DM, 2, "before");
    let mut h = Harness::mem_opts(server, |p| p.open_dm = Some(ch(DM)), 256);
    h.connected().await;
    h.window(DM, &[a]).await;
    h.conn().fail_next_dials(1);
    h.server.script(|s| s.force_full = true);
    h.server.cut_all();
    let b = h.server.post(DM, 2, "while away");
    h.until("second auth", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    h.window(DM, &[a, b]).await;
    h.finish().await;
}

/// More was missed than one revalidation reads (latest page plus five
/// `after` pages): the window shows the newest page alone, without a hole.
#[tokio::test(start_paused = true)]
async fn a_revalidation_gap_beyond_the_page_cap_replaces_the_window() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let mut before = Vec::new();
    for i in 0..10 {
        before.push(h.server.post(1, 2, &format!("before {i}")));
    }
    h.window(1, &before).await;
    h.conn().fail_next_dials(1);
    h.server.script(|s| s.force_full = true);
    h.server.cut_all();
    for i in 0..700 {
        h.server.post(1, 2, &format!("while away {i}"));
    }
    h.until("second auth", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    let all = h.server.message_ids(1);
    let newest = all[all.len() - owncord_testserver::HISTORY_PAGE..].to_vec();
    h.window(1, &newest).await;
    h.finish().await;
}

/// History whose replies wait while the gate is closed. The page is read
/// when the fetch starts, so it shows the store as it was then.
pub(super) struct HeldHistory {
    inner: Arc<dyn HistorySource>,
    pub(super) open: watch::Sender<bool>,
    held: Arc<std::sync::atomic::AtomicUsize>,
    /// Held replies dropped before they were released (the fetch was
    /// stopped).
    abandoned: Arc<std::sync::atomic::AtomicUsize>,
    /// The next this many fetches fail with HTTP `fail_status`.
    pub(super) fail_next: Arc<std::sync::atomic::AtomicUsize>,
    fail_status: Arc<std::sync::atomic::AtomicU16>,
    /// Fetches started.
    pub(super) calls: Arc<std::sync::atomic::AtomicUsize>,
}

/// Counts a held reply dropped before its release.
struct Abandon(Option<Arc<std::sync::atomic::AtomicUsize>>);

impl Drop for Abandon {
    fn drop(&mut self) {
        if let Some(n) = self.0.take() {
            n.fetch_add(1, Ordering::SeqCst);
        }
    }
}

impl HeldHistory {
    pub(super) fn new(inner: Arc<dyn HistorySource>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            open: watch::Sender::new(true),
            held: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            abandoned: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            fail_next: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            fail_status: Arc::new(std::sync::atomic::AtomicU16::new(503)),
            calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        })
    }

    pub(super) fn held(&self) -> usize {
        self.held.load(Ordering::SeqCst)
    }
}

impl HistorySource for HeldHistory {
    fn fetch(
        &self,
        channel: ChannelId,
        query: owncord_core::HistoryQuery,
    ) -> owncord_core::connection::BoxFuture<
        'static,
        Result<owncord_proto::payloads::MessagePage, owncord_core::ApiError>,
    > {
        let read = self.inner.fetch(channel, query);
        let mut open = self.open.subscribe();
        let held = Arc::clone(&self.held);
        let abandoned = Arc::clone(&self.abandoned);
        self.calls.fetch_add(1, Ordering::SeqCst);
        let fail = self
            .fail_next
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok();
        let status = self.fail_status.load(Ordering::SeqCst);
        Box::pin(async move {
            if fail {
                return Err(owncord_core::ApiError::Transport(
                    owncord_transport::TransportError::Http {
                        status,
                        api_code: None,
                    },
                ));
            }
            let page = read.await;
            if !*open.borrow_and_update() {
                held.fetch_add(1, Ordering::SeqCst);
                let mut guard = Abandon(Some(abandoned));
                let _ = open.wait_for(|o| *o).await;
                guard.0 = None;
            }
            page
        })
    }
    fn around(
        &self,
        channel: ChannelId,
        message: owncord_proto::MessageId,
    ) -> owncord_core::connection::BoxFuture<
        'static,
        Result<owncord_proto::payloads::AroundPage, owncord_core::ApiError>,
    > {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.around(channel, message)
    }
}

/// A message delivered live while a revalidation that cannot close its gap
/// is in flight stays in the window next to the newest page.
#[tokio::test(start_paused = true)]
async fn a_live_message_during_a_gap_fetch_stays_in_the_window() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    let history = HeldHistory::new(server.history());
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), history.clone());
    h.conn = Some(conn);
    h.connected().await;
    let mut before = Vec::new();
    for i in 0..10 {
        before.push(h.server.post(1, 2, &format!("before {i}")));
    }
    h.window(1, &before).await;
    h.conn().fail_next_dials(1);
    h.server.script(|s| s.force_full = true);
    h.server.cut_all();
    for i in 0..700 {
        h.server.post(1, 2, &format!("while away {i}"));
    }
    let newest_page = {
        let all = h.server.message_ids(1);
        all[all.len() - owncord_testserver::HISTORY_PAGE..].to_vec()
    };
    history.open.send_replace(false);
    h.until("second auth", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    h.until("fetch held", Duration::from_secs(60), |_| {
        history.held() >= 1
    })
    .await;
    // Delivered live while the newest page waits.
    let live = h.server.post(1, 2, "live");
    h.until("live row shown", Duration::from_secs(60), |h| {
        h.ids(1).last() == Some(&live)
    })
    .await;
    history.open.send_replace(true);
    let mut want = newest_page;
    want.push(live);
    h.window(1, &want).await;
    h.finish().await;
}

/// A newer revalidation of a window stops the one still running for it.
#[tokio::test(start_paused = true)]
async fn a_newer_fetch_of_a_window_stops_the_older_one() {
    let server = server();
    let conn = MemConnector::new(server.clone());
    let history = HeldHistory::new(server.history());
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), history.clone());
    h.conn = Some(conn);
    h.connected().await;
    let a = h.server.post(1, 2, "a");
    h.window(1, &[a]).await;
    history.open.send_replace(false);
    for n in 2..=3 {
        h.conn().fail_next_dials(1);
        h.server.script(|s| s.force_full = true);
        h.server.cut_all();
        h.until("next auth", Duration::from_secs(60), |h| {
            h.auths().len() >= n
        })
        .await;
        h.connected().await;
        h.until("fetch held", Duration::from_secs(60), |_| {
            history.held() >= n - 1
        })
        .await;
    }
    h.until("older fetch stopped", Duration::from_secs(5), |_| {
        history.abandoned.load(Ordering::SeqCst) >= 1
    })
    .await;
    history.open.send_replace(true);
    h.window(1, &[a]).await;
    h.finish().await;
}

/// A focused channel is read once more; one left before then is not.
#[tokio::test(start_paused = true)]
async fn only_the_channel_still_on_screen_is_read_again() {
    let server = server();
    let a = server.post(1, 2, "a");
    let b = server.post(2, 2, "b");
    let conn = MemConnector::new(server.clone());
    let history = HeldHistory::new(server.history());
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), history.clone());
    h.conn = Some(conn);
    h.connected().await;
    h.window(1, &[a]).await;
    h.panes.send_modify(|p| p.main_channel = Some(ch(2)));
    h.window(2, &[b]).await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(history.calls.load(Ordering::SeqCst), 3);
    h.finish().await;
}

/// A revalidation that fails is tried again after a short wait, without
/// waiting for the next connection.
#[tokio::test(start_paused = true)]
async fn a_failed_fetch_is_retried() {
    let server = server();
    let a = server.post(1, 2, "a");
    let conn = MemConnector::new(server.clone());
    let history = HeldHistory::new(server.history());
    history.fail_next.store(2, Ordering::SeqCst);
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), history.clone());
    h.conn = Some(conn);
    h.connected().await;
    h.until("window rows", Duration::from_secs(30), |h| h.ids(1) == [a])
        .await;
    assert_eq!(h.auths().len(), 1, "no reconnect was needed");
    h.finish().await;
}

/// Every try to bring an open DM up to date failed: it is read again while
/// it stays on screen, and at once after a reconnect that replays events,
/// which leaves other DMs alone.
#[tokio::test(start_paused = true)]
async fn an_open_dm_left_behind_is_read_again() {
    for reconnect in [false, true] {
        let server = server();
        let a = server.post(DM, 2, "before");
        let conn = MemConnector::new(server.clone());
        let history = HeldHistory::new(server.history());
        let panes = |p: &mut VisiblePanes| p.open_dm = Some(ch(DM));
        let source = Arc::new(conn.clone());
        let mut h = Harness::with_opts(server, source, history.clone(), panes, 256);
        h.conn = Some(conn);
        h.connected().await;
        h.window(DM, &[a]).await;

        h.conn().fail_next_dials(1);
        h.server.script(|s| s.force_full = true);
        h.server.cut_all();
        let b = h.server.post(DM, 2, "while away");
        history.fail_next.store(1000, Ordering::SeqCst);
        h.until("second auth", Duration::from_secs(60), |h| {
            h.auths().len() >= 2
        })
        .await;
        h.connected().await;
        tokio::time::sleep(Duration::from_secs(20)).await;
        assert_eq!(h.ids(DM), [a], "nothing could be read");
        history.fail_next.store(0, Ordering::SeqCst);
        let start = Instant::now();
        if reconnect {
            h.server.cut_all();
        }
        h.window(DM, &[a, b]).await;
        assert_eq!(start.elapsed() < Duration::from_secs(10), reconnect);
        assert_eq!(h.auths().len(), if reconnect { 3 } else { 2 });
        h.finish().await;
    }
}

/// A revalidation refused with a 4xx (here a deleted channel) is not tried
/// again by itself: the window says so, and is read when the reader asks
/// again or on the next connection.
#[tokio::test(start_paused = true)]
async fn a_refused_fetch_is_not_retried() {
    let server = server();
    let a = server.post(1, 2, "a");
    let conn = MemConnector::new(server.clone());
    let history = HeldHistory::new(server.history());
    history.fail_status.store(404, Ordering::SeqCst);
    history.fail_next.store(1, Ordering::SeqCst);
    let mut h = Harness::with(server.clone(), Arc::new(conn.clone()), history.clone());
    h.conn = Some(conn);
    h.connected().await;
    h.until("fetch refused", Duration::from_secs(30), |_| {
        history.fail_next.load(Ordering::SeqCst) == 0
    })
    .await;
    let calls = history.calls.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(history.calls.load(Ordering::SeqCst), calls, "no retry");
    assert!(h.ids(1).is_empty());
    let window = WindowKey(ch(1));
    assert_eq!(h.view.history[&window].0, HistoryEdge::Failed);
    // The reader asks again: the newest page is read, not an older one.
    h.handle
        .command(SessionCommand::LoadOlder { window })
        .unwrap();
    h.window(1, &[a]).await;
    assert_eq!(h.view.history[&window].0, HistoryEdge::End);
    h.finish().await;
}

/// A resume answered from the buffer leaves `full_state` owed: the next
/// auth asks again until a full resync answers it.
#[tokio::test(start_paused = true)]
async fn full_state_stays_owed_until_a_full_resync() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.server.script(|s| s.ignore_full_state = true);
    h.server
        .broadcast_wrong("chat_message", json!({"id": "not a number"}));
    h.until("first resync", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    assert_eq!(h.auths()[1]["payload"]["full_state"], true);
    h.server.cut_all();
    h.until("second resync", Duration::from_secs(60), |h| {
        h.auths().len() >= 3
    })
    .await;
    h.connected().await;
    assert_eq!(h.auths()[2]["payload"]["full_state"], true, "still owed");
    h.server.cut_all();
    h.until("third resync", Duration::from_secs(60), |h| {
        h.auths().len() >= 4
    })
    .await;
    assert_ne!(h.auths()[3]["payload"]["full_state"], true, "settled");
    h.finish().await;
}
