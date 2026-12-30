//! What a reconnect reads again over REST: counts the history requests
//! that follow a lost connection.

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

use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_core::actions::MessageAction;
use owncord_core::connection::BoxFuture;
use owncord_core::error::ApiError;
use owncord_core::history::HistoryQuery;
use owncord_core::{HistorySource, SessionCommand, VisiblePanes, WindowKey, new_request_id};
use owncord_proto::payloads::{AroundPage, MessagePage, ReactionAction};
use owncord_proto::{ChannelId, MessageId, SessionId};
use owncord_testserver::{FakeServer, MemConnector};
use owncord_transport::TransportError;
use serde_json::json;
use tokio::sync::oneshot;

use common::{Harness, ME, TOKEN, ch};

const DM: i64 = 1_000;

/// History that notes each page read and answers after a round trip.
struct Counted {
    inner: Arc<dyn HistorySource>,
    reads: Arc<Mutex<Vec<(i64, HistoryQuery)>>>,
    /// How many reads of a newest page fail next.
    failing: Arc<Mutex<u32>>,
    /// The same for older pages.
    failing_older: Arc<Mutex<u32>>,
}

impl HistorySource for Counted {
    fn fetch(
        &self,
        channel: ChannelId,
        query: HistoryQuery,
    ) -> BoxFuture<'static, Result<MessagePage, ApiError>> {
        self.reads.lock().unwrap().push((channel.get(), query));
        let page = self.inner.fetch(channel, query);
        let failing = match query {
            HistoryQuery::Before(_) => &self.failing_older,
            _ => &self.failing,
        };
        let mut failing = failing.lock().unwrap();
        let of_kind = matches!(query, HistoryQuery::Latest | HistoryQuery::Before(_));
        let fails = *failing > 0 && of_kind;
        *failing -= u32::from(fails);
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if fails {
                return Err(TransportError::Closed.into());
            }
            page.await
        })
    }

    fn around(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> BoxFuture<'static, Result<AroundPage, ApiError>> {
        self.inner.around(channel, message)
    }
}

/// A session on channel 1 whose reads are noted.
struct Reads {
    h: Harness,
    reads: Arc<Mutex<Vec<(i64, HistoryQuery)>>>,
    failing: Arc<Mutex<u32>>,
    failing_older: Arc<Mutex<u32>>,
}

impl Deref for Reads {
    type Target = Harness;
    fn deref(&self) -> &Harness {
        &self.h
    }
}

impl DerefMut for Reads {
    fn deref_mut(&mut self) -> &mut Harness {
        &mut self.h
    }
}

impl Reads {
    async fn connected(server: FakeServer) -> Self {
        server.add_account(TOKEN, ME, "me");
        let conn = MemConnector::new(server.clone());
        let on_screen = VisiblePanes {
            session_id: SessionId::new(1),
            main_channel: Some(ch(1)),
            ..VisiblePanes::default()
        };
        let reads = Arc::default();
        let failing = Arc::default();
        let failing_older = Arc::default();
        let mut h = Harness::spawn(server.clone(), on_screen, 64, |p| {
            p.connector = Arc::new(conn.clone());
            p.history = Arc::new(Counted {
                inner: server.history(),
                reads: Arc::clone(&reads),
                failing: Arc::clone(&failing),
                failing_older: Arc::clone(&failing_older),
            });
        });
        h.conn = Some(conn);
        let mut h = Self {
            h,
            reads,
            failing,
            failing_older,
        };
        h.until("connected", |h| h.is_connected()).await;
        h
    }

    async fn until(&mut self, what: &str, f: impl FnMut(&mut Harness) -> bool) {
        self.h.wait(what, Duration::from_secs(120), f).await;
    }

    async fn rows(&mut self, channel: i64, want: &[i64]) {
        self.until("the rows", |h| {
            h.pump();
            h.view.server_ids(WindowKey(ch(channel))) == want
        })
        .await;
    }

    fn open(&self, channel: i64) {
        self.panes
            .send_modify(|p| p.main_channel = Some(ch(channel)));
    }

    /// Shows the direct message and no channel.
    async fn only_dm(&mut self) {
        self.panes.send_modify(|p| {
            p.main_channel = None;
            p.open_dm = Some(ch(DM));
        });
        self.at_rest().await;
    }

    /// Loses the connection, runs `away`, and returns what was read once
    /// the session is back and at rest.
    async fn reconnect(&mut self, away: impl FnOnce(&FakeServer)) -> Vec<(i64, HistoryQuery)> {
        self.conn().fail_next_dials(1);
        self.server.cut_all();
        self.until("offline", |h| !h.is_connected()).await;
        away(&self.server);
        self.reads.lock().unwrap().clear();
        self.until("back", |h| h.is_connected()).await;
        self.at_rest().await
    }

    /// Waits until no read is due any more and takes the reads so far.
    async fn at_rest(&mut self) -> Vec<(i64, HistoryQuery)> {
        tokio::time::sleep(Duration::from_secs(20)).await;
        std::mem::take(&mut *self.reads.lock().unwrap())
    }
}

/// A server with an open direct message, [`DM`].
fn with_dm() -> FakeServer {
    let server = FakeServer::new();
    assert_eq!(server.add_dm(2, 0), DM);
    server
}

fn channels(reads: &[(i64, HistoryQuery)]) -> Vec<i64> {
    let mut all: Vec<i64> = reads.iter().map(|(c, _)| *c).collect();
    all.dedup();
    all
}

/// A hidden channel is not read after a reconnect, whether the server
/// replays or starts over; opening it reads it and shows what was missed.
#[tokio::test(start_paused = true)]
async fn a_reconnect_reads_only_the_channel_on_screen() {
    let server = FakeServer::new();
    let one = server.post(1, 2, "one");
    let two = server.post(2, 2, "two");
    let mut h = Reads::connected(server).await;
    h.rows(1, &[one]).await;
    h.open(2);
    h.rows(2, &[two]).await;
    h.at_rest().await;

    let reads = h.reconnect(|_| {}).await;
    assert_eq!(channels(&reads), [2], "after a replay");
    let reads = h.reconnect(|s| s.script(|s| s.force_full = true)).await;
    assert_eq!(channels(&reads), [2], "after a full resync");

    let mut missed = 0;
    let reads = h
        .reconnect(|s| missed = s.post_unheard(1, 2, "missed"))
        .await;
    assert_eq!(channels(&reads), [2]);
    h.open(1);
    h.rows(1, &[one, missed]).await;
    assert_eq!(channels(&h.at_rest().await), [1]);
    h.finish().await;
}

/// A message replayed for a channel or thread off screen says nothing of the
/// ones missed before it: its window gets them all with the read when it is
/// opened, never one without the others.
#[tokio::test(start_paused = true)]
async fn a_hidden_window_gets_what_it_missed_in_one_piece() {
    for thread in [false, true] {
        let show = |h: &Reads| {
            h.panes.send_modify(|p| match thread {
                true => p.thread = Some(ch(1)),
                false => p.main_channel = Some(ch(1)),
            });
        };
        let server = FakeServer::new();
        let held = server.post(1, 2, "held");
        let mut h = Reads::connected(server).await;
        show(&h);
        h.rows(1, &[held]).await;
        h.panes.send_modify(|p| p.thread = None);
        h.open(2);
        h.at_rest().await;

        // The server says nothing of these but goes on counting, so the
        // resume starts after them.
        let missed: Vec<i64> = (0..3).map(|_| h.server.post(1, 2, "missed")).collect();
        let other = h.server.post(2, 2, "elsewhere");
        h.rows(2, &[other]).await;
        let mut last = 0;
        h.reconnect(|s| last = s.post(1, 2, "while away")).await;
        h.rows(1, &[held]).await;

        show(&h);
        let all: Vec<i64> = [held].into_iter().chain(missed).chain([last]).collect();
        h.until("what was missed", |h| {
            let mut whole = false;
            for g in h.acc.take_all() {
                h.view.apply_all(std::iter::once(&g));
                let ids = h.view.server_ids(WindowKey(ch(1)));
                assert!(ids == [held] || ids == all, "{ids:?}, thread {thread}");
                whole = ids == all;
            }
            whole
        })
        .await;
        h.finish().await;
    }
}

/// A row's total of 👍, by message id.
fn thumbs(h: &mut Harness, channel: i64) -> Vec<(i64, u32)> {
    h.pump();
    let rows = h.view.windows.get(&WindowKey(ch(channel))).unwrap().iter();
    rows.map(|r| {
        (
            r.server_id().unwrap().get(),
            r.reactions.first().map_or(0, |r| r.count),
        )
    })
    .collect()
}

/// Another member reacts to each of `ids` once.
fn react(server: &FakeServer, channel: i64, ids: &[i64]) {
    server.add_account("other", 2, "other");
    for id in ids {
        let device = server.virtual_device("other");
        device.send(
            "reaction_add",
            json!({"channel_id": channel, "message_id": id, "emoji": "👍"}),
        );
    }
    server.cut_token("other");
}

/// Many replayed reactions cost a few pages, not a read per message, and
/// each total is right.
#[tokio::test(start_paused = true)]
async fn many_replayed_reactions_are_read_with_the_pages() {
    for channel in [1, DM] {
        let server = with_dm();
        let mut h = Reads::connected(server).await;
        if channel == DM {
            h.panes.send_modify(|p| p.open_dm = Some(ch(DM)));
        }
        h.at_rest().await;
        let ids: Vec<i64> = (0..200)
            .map(|n| h.server.post(channel, 2, &format!("{n}")))
            .collect();
        h.rows(channel, &ids).await;
        let reads = h.reconnect(|s| react(s, channel, &ids)).await;
        let singles = singles(&reads);
        assert!(singles <= 16, "{singles} single reads in {channel}");
        assert!(reads.len() <= 32, "{} reads in {channel}", reads.len());
        let want: Vec<_> = ids.iter().map(|id| (*id, 1)).collect();
        assert_eq!(thumbs(&mut h, channel), want);
        h.finish().await;
    }
}

fn singles(reads: &[(i64, HistoryQuery)]) -> usize {
    let single = |(_, q): &&_| matches!(q, HistoryQuery::Message(_));
    reads.iter().filter(single).count()
}

/// Edge case: that read of the whole conversation fails, all its tries. It
/// comes again without another reconnect.
#[tokio::test(start_paused = true)]
async fn a_failed_read_of_many_reactions_comes_again() {
    let mut h = Reads::connected(with_dm()).await;
    h.only_dm().await;
    let ids: Vec<i64> = (0..40).map(|_| h.server.post(DM, 2, "hi")).collect();
    h.rows(DM, &ids).await;
    *h.failing.lock().unwrap() = 4;
    let reads = h.reconnect(|s| react(s, DM, &ids)).await;
    let whole = |reads: &[(i64, HistoryQuery)]| reads.len() - singles(reads);
    assert_eq!(whole(&reads), 4, "{reads:?}");
    assert_eq!(h.at_rest().await, [(DM, HistoryQuery::Latest)]);
    assert!(h.at_rest().await.is_empty());
    let want: Vec<_> = ids.iter().map(|id| (*id, 1)).collect();
    assert_eq!(thumbs(&mut h, DM), want);
    h.finish().await;
}

/// Edge case: a long window. Many reactions read its pages, down to its
/// oldest message; a few read their messages.
#[tokio::test(start_paused = true)]
async fn many_reactions_in_a_long_window_read_its_pages() {
    for (reacted, alone, pages) in [(40, 0, 4..=8), (10, 10, 0..=2)] {
        let mut h = Reads::connected(FakeServer::new()).await;
        h.at_rest().await;
        let ids: Vec<i64> = (0..400).map(|_| h.server.post(1, 2, "hi")).collect();
        h.rows(1, &ids).await;
        let (none, some) = ids.split_at(400 - reacted);
        let reads = h.reconnect(|s| react(s, 1, some)).await;
        assert_eq!(singles(&reads), alone, "{reads:?}");
        assert!(pages.contains(&(reads.len() - alone)), "{reads:?}");
        let want: Vec<_> = (none.iter().map(|id| (*id, 0)))
            .chain(some.iter().map(|id| (*id, 1)))
            .collect();
        assert_eq!(thumbs(&mut h, 1), want);
        h.finish().await;
    }
}

/// Edge case: an older page of that read fails, all its tries. The window
/// keeps every message, and the read comes again.
#[tokio::test(start_paused = true)]
async fn a_failed_older_page_drops_no_messages() {
    let mut h = Reads::connected(FakeServer::new()).await;
    h.at_rest().await;
    let ids: Vec<i64> = (0..400).map(|_| h.server.post(1, 2, "hi")).collect();
    h.rows(1, &ids).await;
    *h.failing_older.lock().unwrap() = 4;
    h.reconnect(|s| react(s, 1, &ids[300..])).await;
    assert_eq!(*h.failing_older.lock().unwrap(), 0);
    let held: Vec<i64> = thumbs(&mut h, 1).into_iter().map(|(id, _)| id).collect();
    assert_eq!(held, ids);
    h.at_rest().await;
    let want: Vec<_> = (ids.iter().enumerate())
        .map(|(n, id)| (*id, u32::from(n >= 300)))
        .collect();
    assert_eq!(thumbs(&mut h, 1), want);
    h.finish().await;
}

/// A reaction in a direct message whose answer never came: after the
/// reconnect, which does not read the conversation again, its message is
/// read alone and shows the server's total.
#[tokio::test(start_paused = true)]
async fn an_unanswered_reaction_in_a_dm_is_read_after_the_reconnect() {
    let mut h = Reads::connected(with_dm()).await;
    h.only_dm().await;
    let one = h.server.post(DM, 2, "one");
    h.rows(DM, &[one]).await;
    h.at_rest().await;

    h.server.freeze_all();
    let message = MessageId::new(one).unwrap();
    let (reply, _answer) = oneshot::channel();
    let act = SessionCommand::Act {
        request: new_request_id(),
        channel: ch(DM),
        message,
        action: MessageAction::React {
            emoji: "👍".into(),
            action: ReactionAction::Add,
        },
        reply,
    };
    h.handle.command(act).unwrap();
    h.until("shown at once", |h| thumbs(h, DM) == [(one, 1)])
        .await;
    let reads = h.reconnect(|_| {}).await;
    assert_eq!(reads, [(DM, HistoryQuery::Message(message))]);
    assert_eq!(thumbs(&mut h, DM), [(one, 0)]);
    h.finish().await;
}

/// Edge case: a single replayed reaction still reads its one message, and
/// one in a hidden channel reads nothing.
#[tokio::test(start_paused = true)]
async fn a_single_replayed_reaction_reads_its_message() {
    let mut h = Reads::connected(FakeServer::new()).await;
    let one = h.server.post(1, 2, "one");
    h.rows(1, &[one]).await;
    h.open(2);
    h.at_rest().await;
    let two = h.server.post(2, 2, "two");
    h.rows(2, &[two]).await;
    let reads = h
        .reconnect(|s| {
            react(s, 1, &[one]);
            react(s, 2, &[two]);
        })
        .await;
    let single = HistoryQuery::Message(MessageId::new(two).unwrap());
    assert_eq!(reads.iter().filter(|r| **r == (2, single)).count(), 1);
    assert!(reads.iter().all(|(c, _)| *c == 2), "{reads:?}");
    assert_eq!(thumbs(&mut h, 2), [(two, 1)]);
    h.finish().await;
}

/// Edge case: a channel opened while the connection was away is the one on
/// screen when it comes back, and a hidden DM is read after a full resync,
/// since its messages come without being asked for.
#[tokio::test(start_paused = true)]
async fn a_switch_while_offline_and_a_hidden_dm_are_read() {
    let server = FakeServer::new();
    let one = server.post(1, 2, "one");
    let two = server.post(2, 2, "two");
    let dm = server.post(DM, 2, "a DM");
    let mut h = Reads::connected(server).await;
    h.panes.send_modify(|p| p.open_dm = Some(ch(DM)));
    h.rows(1, &[one]).await;
    h.rows(DM, &[dm]).await;
    h.panes.send_modify(|p| p.open_dm = None);
    h.at_rest().await;

    let panes = h.panes.clone();
    let mut later = 0;
    let reads = h
        .reconnect(|s| {
            panes.send_modify(|p| p.main_channel = Some(ch(2)));
            later = s.post(DM, 2, "while away");
            s.script(|s| s.force_full = true);
        })
        .await;
    let mut read = channels(&reads);
    read.sort_unstable();
    read.dedup();
    assert_eq!(read, [2, DM]);
    h.rows(2, &[two]).await;
    h.rows(DM, &[dm, later]).await;
    h.finish().await;
}
