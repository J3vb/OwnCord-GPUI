//! History paging (section 4.8) through the session command path against
//! the fake server: older pages up to the channel's first message, and a
//! live message arriving between pages.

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

use std::time::Duration;

use owncord_core::{ConnectionState, HistoryEdge, SessionCommand, WindowKey};
use owncord_proto::ChannelId;
use owncord_testserver::FakeServer;

use common::{Harness, ME, TOKEN, panes};

fn w() -> WindowKey {
    WindowKey(ChannelId::new(1).unwrap())
}

/// A session on channel 1, read as its window.
trait PagingHarness {
    fn new(server: &FakeServer) -> Self;
    fn ids(&mut self) -> Vec<i64>;
    fn older(&self) -> Option<HistoryEdge>;
    async fn until(&mut self, what: &str, f: impl FnMut(&mut Self) -> bool);
}

impl PagingHarness for Harness {
    fn new(server: &FakeServer) -> Self {
        Harness::spawn(server.clone(), panes(), 16, |_| {})
    }

    fn ids(&mut self) -> Vec<i64> {
        let groups = self.acc.take_all();
        self.view.apply_all(groups.iter());
        self.view.server_ids(w())
    }

    fn older(&self) -> Option<HistoryEdge> {
        self.view.history.get(&w()).map(|e| e.0)
    }

    async fn until(&mut self, what: &str, f: impl FnMut(&mut Self) -> bool) {
        self.wait(what, Duration::from_secs(120), f).await;
    }
}

#[tokio::test(start_paused = true)]
async fn older_pages_reach_the_first_message_with_a_live_message_between() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    for i in 0..250 {
        server.post(1, 2, &format!("m{i}"));
    }
    let all = server.message_ids(1);
    let mut h = Harness::new(&server);
    h.until("connected", |h| {
        matches!(
            *h.handle.state().borrow(),
            ConnectionState::Connected { .. }
        )
    })
    .await;
    let newest: Vec<i64> = all[all.len() - 100..].to_vec();
    h.until("newest page", |h| h.ids() == newest).await;
    assert_eq!(h.older(), Some(HistoryEdge::More));

    h.handle
        .command(SessionCommand::LoadOlder { window: w() })
        .unwrap();
    h.until("first older page", |h| h.ids().len() == 200).await;
    let live = server.post(1, 2, "live");
    h.until("live row at the bottom", |h| h.ids().last() == Some(&live))
        .await;
    h.handle
        .command(SessionCommand::LoadOlder { window: w() })
        .unwrap();
    let mut want = all.clone();
    want.push(live);
    h.until("every message", |h| h.ids() == want).await;
    h.until("older edge reached", |h| {
        h.ids();
        h.older() == Some(HistoryEdge::End)
    })
    .await;
    h.finish().await;
}

/// A full resync replays nothing: rows the reader paged back to are read
/// again, so a delete missed meanwhile reaches them and nothing else moves.
#[tokio::test(start_paused = true)]
async fn a_full_resync_reads_the_older_rows_again() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    for i in 0..250 {
        server.post(1, 2, &format!("m{i}"));
    }
    let mut want = server.message_ids(1)[50..].to_vec();
    let mut h = Harness::new(&server);
    h.until("newest page", |h| h.ids().len() == 100).await;
    h.handle
        .command(SessionCommand::LoadOlder { window: w() })
        .unwrap();
    h.until("first older page", |h| h.ids() == want).await;

    server.restart_process(1);
    let gone = want.remove(20);
    server.delete(1, gone);
    want.push(server.post(1, 2, "after"));
    h.until("the delete and the new message", |h| h.ids() == want)
        .await;
    assert_eq!(h.older(), Some(HistoryEdge::More));
    h.finish().await;
}

/// Every row on screen is deleted: the messages above them take their place.
#[tokio::test(start_paused = true)]
async fn a_purge_of_all_that_is_shown_brings_the_older_messages() {
    let server = FakeServer::new();
    server.add_account(TOKEN, ME, "me");
    for i in 0..150 {
        server.post(1, 2, &format!("m{i}"));
    }
    let all = server.message_ids(1);
    let mut h = Harness::new(&server);
    h.until("newest page", |h| h.ids() == all[50..]).await;
    // Past the second read of a channel just opened.
    tokio::time::sleep(Duration::from_secs(5)).await;
    for id in &all[50..] {
        server.delete(1, *id);
    }
    h.until("the page above", |h| h.ids() == all[..50]).await;
    h.until("the start", |h| h.older() == Some(HistoryEdge::End))
        .await;
    h.finish().await;
}
