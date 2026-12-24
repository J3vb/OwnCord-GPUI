//! DM message requests through the client against the fake server: the inbox
//! read at every connection, live `dm_request` frames, the four decisions,
//! and the races between reads, frames and decisions (D-135). Every user is
//! a client of their own on one fake server, under paused tokio time
//! (G-120).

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

use std::sync::Arc;
use std::time::Duration;

use owncord_client::{Client, ClientHandle, ClientTimings, ConnectParams, DmError};
use owncord_core::{
    ConnectionState, DeltaView, DmRow, InboxState, RequestDecision, RequestRow, SessionConfig,
    VisiblePanes,
};
use owncord_proto::{ChannelId, DmRequestId, SessionId, UserId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;
use tokio::time::Instant;

/// The recipient of every request below.
const ME: i64 = 7;

fn uid(n: i64) -> UserId {
    UserId::new(n).unwrap()
}

fn rid(n: i64) -> DmRequestId {
    DmRequestId::new(n).unwrap()
}

fn cid(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

/// One signed-in user: a client, its session and the view of its deltas.
struct User {
    _client: Client,
    h: ClientHandle,
    sid: SessionId,
    view: DeltaView,
}

impl User {
    async fn join(server: &FakeServer, id: i64) -> Self {
        let token = format!("device-{id}");
        server.add_account(&token, id, &format!("user{id}"));
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
        let h = client.handle();
        let sid = h
            .connect(ConnectParams {
                profile: format!("fake/{token}"),
                token: SecretString::from(token),
                connector: Arc::new(MemConnector::new(server.clone())),
                history: server.history_for(id),
                dms: server.dms_for(id),
                assets: server.assets(),
                warm: None,
                search: server.search(),
                profile_source: server.profile(),
                privacy_source: server.privacy(),
                channels_source: server.channel_routes(),
                uploads: server.uploads(),
                config: SessionConfig::default(),
                clock: Arc::new(ManualClock::new(1_800_000_000_000)),
                identity_public_key: None,
                first_sign_in: false,
                leave_owed: false,
                account: None,
                server: None,
                media: None,
            })
            .await
            .unwrap();
        let st = h.connection_state(sid).unwrap();
        until("connected", || {
            matches!(*st.borrow(), ConnectionState::Connected { .. })
        })
        .await;
        Self {
            _client: client,
            h,
            sid,
            view: DeltaView::default(),
        }
    }

    fn pump(&mut self) {
        let groups = self.h.deltas().take_all();
        self.view.apply_all(groups.iter());
    }

    async fn until(&mut self, what: &str, f: impl Fn(&DeltaView) -> bool) {
        let end = Instant::now() + Duration::from_secs(120);
        loop {
            self.pump();
            if f(&self.view) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// The waiting requests' ids, newest first.
    fn requests(&mut self) -> Vec<i64> {
        self.pump();
        self.view.dm_requests.iter().map(|r| r.id.get()).collect()
    }

    fn request(&mut self, id: i64) -> Option<Arc<RequestRow>> {
        self.pump();
        self.view
            .dm_requests
            .iter()
            .find(|r| r.id == rid(id))
            .cloned()
    }

    fn dm(&mut self, channel: i64) -> Option<Arc<DmRow>> {
        self.pump();
        self.view.dms.iter().find(|r| r.id == cid(channel)).cloned()
    }

    fn dm_ids(&mut self) -> Vec<i64> {
        self.pump();
        self.view.dms.iter().map(|r| r.id.get()).collect()
    }

    /// Waits until the request list reads `ids`.
    async fn until_requests(&mut self, ids: &[i64]) {
        let want: Vec<i64> = ids.to_vec();
        self.until(&format!("requests {want:?}"), |v| {
            v.dm_requests.iter().map(|r| r.id.get()).collect::<Vec<_>>() == want
        })
        .await;
    }
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(500)).await;
}

#[tokio::test(start_paused = true)]
async fn the_inbox_arrives_after_ready_and_holds_no_dm() {
    let server = FakeServer::new();
    let first = server.stage_dm_request(ME, 21, "hello there");
    let second = server.stage_dm_request(ME, 22, "hi, stranger");
    let mut me = User::join(&server, ME).await;

    me.until_requests(&[second, first]).await;
    let row = me.request(second).unwrap();
    assert_eq!(row.sender.id, uid(22));
    assert_eq!(&*row.sender.username, "user22");
    assert_eq!(row.preview.as_ref().unwrap().content.text(), "hi, stranger");
    assert_eq!(Some(row.channel.get()), server.dm_request_channel(second));
    // A waiting request's DM is not an open DM: no row, no counters.
    assert!(me.dm_ids().is_empty());
    assert!(me.dm(row.channel.get()).is_none());
}

/// A read that fails says so and keeps what a frame brought; Retry reads
/// the list again.
#[tokio::test(start_paused = true)]
async fn a_failed_inbox_read_says_so_and_a_retry_brings_the_list() {
    let server = FakeServer::new();
    let old = server.stage_dm_request(ME, 21, "hello there");
    // Core tries a read a few times itself before it gives up.
    server.fail_next_request_reads(u32::MAX);
    let mut me = User::join(&server, ME).await;
    me.until("the failed read", |v| v.dm_inbox == InboxState::Failed)
        .await;
    assert!(me.requests().is_empty());

    let live = server.add_dm_request(ME, 22, "hi, stranger");
    me.until_requests(&[live]).await;
    assert_eq!(me.view.dm_inbox, InboxState::Failed, "a frame is no list");

    // The first Retry fails too, the second one lands.
    me.h.read_requests(me.sid).unwrap();
    me.until("the retry", |v| v.dm_inbox == InboxState::Reading)
        .await;
    me.until("the retry failed", |v| v.dm_inbox == InboxState::Failed)
        .await;
    assert_eq!(me.requests(), vec![live]);
    server.fail_next_request_reads(0);
    me.h.read_requests(me.sid).unwrap();
    me.until("the read list", |v| v.dm_inbox == InboxState::Ready)
        .await;
    assert_eq!(me.requests(), vec![live, old]);
}

#[tokio::test(start_paused = true)]
async fn a_live_request_adds_a_row_and_a_frame_that_settles_it_removes_it() {
    let server = FakeServer::new();
    let mut me = User::join(&server, ME).await;
    settle().await;
    assert!(me.requests().is_empty());

    let a = server.add_dm_request(ME, 21, "first");
    me.until_requests(&[a]).await;
    let b = server.add_dm_request(ME, 22, "second");
    me.until_requests(&[b, a]).await;
    assert_eq!(
        me.request(a)
            .unwrap()
            .preview
            .as_ref()
            .unwrap()
            .content
            .text(),
        "first"
    );

    // Another device ignores one: its frame carries the new state.
    server.decide_request_elsewhere(ME, a, RequestDecision::Ignore);
    me.until_requests(&[b]).await;
    assert!(me.dm_ids().is_empty());
}

#[tokio::test(start_paused = true)]
async fn accepting_moves_the_request_into_the_dm_list() {
    let server = FakeServer::new();
    let r = server.stage_dm_request(ME, 21, "hi, stranger");
    let other = server.stage_dm_request(ME, 22, "later");
    let mut me = User::join(&server, ME).await;
    me.until_requests(&[other, r]).await;
    let channel = me.request(r).unwrap().channel;

    let opened = me.h.accept_dm_request(me.sid, rid(r)).await.unwrap();
    assert_eq!(opened, channel);
    assert_eq!(server.dm_request_state(r), Some("accepted"));
    // The answer comes once the DM list holds the DM and the request left.
    me.pump();
    assert_eq!(me.requests(), vec![other]);
    let dm = me.dm(channel.get()).expect("the DM is open");
    assert_eq!(dm.peers[0].id, uid(21));
    assert_eq!(
        dm.preview.text(),
        "hi, stranger",
        "the held message is the last line"
    );

    // The `dm_channel_open` and `dm_request` frames that follow change nothing.
    settle().await;
    assert_eq!(me.requests(), vec![other]);
    assert_eq!(me.dm_ids(), vec![channel.get()]);
    assert_eq!(server.request_calls(), vec![format!("accept {r}")]);
}

#[tokio::test(start_paused = true)]
async fn ignore_and_delete_drop_the_request_and_open_nothing() {
    let server = FakeServer::new();
    let a = server.stage_dm_request(ME, 21, "a");
    let b = server.stage_dm_request(ME, 22, "b");
    let c = server.stage_dm_request(ME, 23, "c");
    let mut me = User::join(&server, ME).await;
    me.until_requests(&[c, b, a]).await;

    me.h.ignore_dm_request(me.sid, rid(a)).await.unwrap();
    assert_eq!(server.dm_request_state(a), Some("ignored"));
    me.h.delete_dm_request(me.sid, rid(b)).await.unwrap();
    assert_eq!(server.dm_request_state(b), Some("deleted"));
    // Gone as soon as the answer is (no waiting on a frame).
    assert_eq!(me.requests(), vec![c]);
    settle().await;
    assert_eq!(me.requests(), vec![c]);
    assert!(me.dm_ids().is_empty());
    assert!(server.blocked().is_empty());
}

/// A block from the inbox and an unblock of the same user, out at once, may
/// reach the server in either order: the list is read again after both.
#[tokio::test(start_paused = true)]
async fn a_block_that_overlaps_an_unblock_reads_the_list_again() {
    let server = FakeServer::new();
    let r = server.stage_dm_request(ME, 21, "buy now");
    // Without its frame, only the overlap asks for the read.
    server.silence_decision_frames();
    let mut me = User::join(&server, ME).await;
    me.until_requests(&[r]).await;
    settle().await;
    let reads = || {
        let calls = server.privacy_calls();
        calls.iter().filter(|c| *c == "GET /api/v1/blocks").count()
    };
    let before = reads();
    let (block, unblock) = tokio::join!(
        me.h.block_dm_request(me.sid, rid(r)),
        me.h.unblock(me.sid, uid(21))
    );
    block.unwrap();
    unblock.unwrap();
    settle().await;
    assert_eq!(reads(), before + 1);
    me.pump();
    assert_eq!(me.view.blocks, server.blocked());
}

#[tokio::test(start_paused = true)]
async fn block_drops_the_request_and_blocks_the_sender() {
    let server = FakeServer::new();
    let r = server.stage_dm_request(ME, 21, "buy now");
    let mut me = User::join(&server, ME).await;
    me.until_requests(&[r]).await;

    me.h.block_dm_request(me.sid, rid(r)).await.unwrap();
    assert_eq!(server.dm_request_state(r), Some("blocked"));
    assert_eq!(me.requests(), Vec::<i64>::new());
    assert_eq!(me.view.blocks, vec![uid(21)], "the session's own list");
    assert_eq!(me.h.blocked_users(me.sid).await.unwrap(), vec![uid(21)]);
    assert!(me.dm_ids().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_resumed_reconnect_reads_the_inbox_again() {
    let server = FakeServer::new();
    let a = server.stage_dm_request(ME, 21, "a");
    let mut me = User::join(&server, ME).await;
    me.until_requests(&[a]).await;
    assert_eq!(server.request_reads(), 1);
    // A sequenced frame gives the client a `last_seq`, so the next auth
    // resumes from the buffer and gets no `ready`.
    me.h.navigate(VisiblePanes {
        session_id: Some(me.sid),
        main_channel: Some(cid(1)),
        window_focused: true,
        main_at_bottom: true,
        ..VisiblePanes::default()
    });
    settle().await;
    server.post(1, 21, "a channel message");
    settle().await;

    // While away: one request staged (its frame is never replayed) and the
    // other decided elsewhere.
    server.cut_token("device-7");
    let b = server.stage_dm_request(ME, 22, "b");
    server.decide_request_quietly(ME, a, RequestDecision::Delete);
    me.until_requests(&[b]).await;
    let auths = server.client_frames_of("device-7", "auth");
    assert_ne!(
        auths[1]["payload"]["last_seq"], 0,
        "the second auth resumed"
    );
    assert_eq!(server.request_reads(), 2, "a resume has no `ready`");
}

#[tokio::test(start_paused = true)]
async fn a_full_resync_reads_the_inbox_again() {
    let server = FakeServer::new();
    let a = server.stage_dm_request(ME, 21, "a");
    let mut me = User::join(&server, ME).await;
    me.until_requests(&[a]).await;

    server.script(|s| s.force_full = true);
    server.cut_token("device-7");
    let b = server.stage_dm_request(ME, 22, "b");
    server.decide_request_quietly(ME, a, RequestDecision::Ignore);
    me.until_requests(&[b]).await;
    settle().await;
    // One read for the `ready`; the `auth_ok` of a full resync adds none.
    assert_eq!(server.request_reads(), 2);
}

// ----- Edge case (a): a read begun before newer state does not undo it ------

/// A read begun before a reconnect's own read, and answered after it with
/// an older snapshot, must not undo the newer list.
#[tokio::test(start_paused = true)]
async fn a_read_begun_before_a_reconnect_does_not_undo_the_newer_list() {
    let server = FakeServer::new();
    let a = server.stage_dm_request(ME, 21, "a");
    server.hold_next_request_reads(1);
    let mut me = User::join(&server, ME).await;
    until("the first read parks", || {
        server.request_reads_waiting() == 1
    })
    .await;
    assert!(me.requests().is_empty(), "the first read is still out");

    // The connection drops; while it is down `a` is decided elsewhere and
    // `b` arrives. The reconnect reads the inbox again and lands first.
    server.cut_token("device-7");
    server.decide_request_quietly(ME, a, RequestDecision::Ignore);
    let b = server.stage_dm_request(ME, 22, "b");
    me.until_requests(&[b]).await;

    // The first read answers now, with the snapshot it took before: `a`.
    server.release_request_reads();
    until("the first read answered", || {
        server.request_reads_waiting() == 0
    })
    .await;
    settle().await;
    assert_eq!(me.requests(), vec![b], "the old snapshot did not land");
}

/// A read begun before a frame keeps the frame's word for that request, and
/// takes the rest of the snapshot.
#[tokio::test(start_paused = true)]
async fn a_read_begun_before_a_frame_does_not_undo_it() {
    let server = FakeServer::new();
    let a = server.stage_dm_request(ME, 21, "a");
    let kept = server.stage_dm_request(ME, 23, "kept");
    server.hold_next_request_reads(1);
    let mut me = User::join(&server, ME).await;
    until("the read parks", || server.request_reads_waiting() == 1).await;

    // Frames arrive while the snapshot (`kept`, `a`) is on its way: `a` is
    // decided elsewhere, `b` is new.
    server.decide_request_elsewhere(ME, a, RequestDecision::Ignore);
    let b = server.add_dm_request(ME, 22, "b");
    me.until_requests(&[b]).await;

    server.release_request_reads();
    until("the read answered", || server.request_reads_waiting() == 0).await;
    // The snapshot still adds what no frame touched, and nothing else.
    me.until_requests(&[b, kept]).await;
    settle().await;
    assert_eq!(me.requests(), vec![b, kept]);
}

/// A decision's answer is as final as a frame: a read begun before it
/// cannot bring the request back.
#[tokio::test(start_paused = true)]
async fn a_read_begun_before_a_decision_does_not_bring_the_request_back() {
    let server = FakeServer::new();
    let a = server.stage_dm_request(ME, 21, "a");
    let keep = server.stage_dm_request(ME, 22, "keep");
    // The frame of a decision goes to the other devices; none reaches this
    // one, so only the answer says the request left.
    server.silence_decision_frames();
    let mut me = User::join(&server, ME).await;
    me.until_requests(&[keep, a]).await;

    // A second read starts (a request read after a reconnect would) and
    // parks with the snapshot `keep`, `a`; then `a` is ignored here.
    server.hold_next_request_reads(1);
    server.cut_token("device-7");
    until("the read parks", || server.request_reads_waiting() == 1).await;
    me.h.ignore_dm_request(me.sid, rid(a)).await.unwrap();
    assert_eq!(me.requests(), vec![keep]);

    server.release_request_reads();
    until("the read answered", || server.request_reads_waiting() == 0).await;
    settle().await;
    assert_eq!(
        me.requests(),
        vec![keep],
        "an ignored request stays ignored"
    );
}

/// The frames of an accept may not reach the device that accepted: the DM
/// still opens, from the list read after the answer.
#[tokio::test(start_paused = true)]
async fn accepting_opens_the_dm_even_when_no_frame_follows() {
    let server = FakeServer::new();
    let r = server.stage_dm_request(ME, 21, "hi, stranger");
    server.silence_decision_frames();
    let mut me = User::join(&server, ME).await;
    me.until_requests(&[r]).await;

    let channel = me.h.accept_dm_request(me.sid, rid(r)).await.unwrap();
    assert_eq!(me.dm_ids(), vec![channel.get()]);
    assert_eq!(me.dm(channel.get()).unwrap().preview.text(), "hi, stranger");
    assert!(me.requests().is_empty());
    settle().await;
    assert_eq!(me.dm_ids(), vec![channel.get()]);
}

/// The accept went through but the DM list cannot be read after it: the
/// request still leaves, and the answer says that its DM is not open yet
/// rather than name one the list does not hold.
#[tokio::test(start_paused = true)]
async fn an_accept_whose_dm_list_read_fails_says_so() {
    let server = FakeServer::new();
    let r = server.stage_dm_request(ME, 21, "hi, stranger");
    server.silence_decision_frames();
    let mut me = User::join(&server, ME).await;
    me.until_requests(&[r]).await;

    server.fail_dm_list(100);
    let answer = me.h.accept_dm_request(me.sid, rid(r)).await;
    assert_eq!(answer, Err(DmError::NotOpenYet));
    assert!(me.requests().is_empty(), "the request still left");
    assert!(me.dm_ids().is_empty());
}

// ----- Edge case (b): a decision on a request the server already removed ----

/// Another device decided and its frame was missed: the row is still here,
/// the decision answers "no longer waiting", and the row leaves because the
/// inbox is read again.
#[tokio::test(start_paused = true)]
async fn a_decision_on_a_request_decided_elsewhere_answers_stale_and_the_row_leaves() {
    let server = FakeServer::new();
    let a = server.add_dm_request(ME, 21, "a");
    let keep = server.add_dm_request(ME, 22, "keep");
    let mut me = User::join(&server, ME).await;
    me.until_requests(&[keep, a]).await;
    let reads = server.request_reads();

    server.decide_request_quietly(ME, a, RequestDecision::Ignore);
    let answer = me.h.ignore_dm_request(me.sid, rid(a)).await;
    assert_eq!(answer, Err(DmError::Stale));
    me.until_requests(&[keep]).await;
    assert_eq!(
        server.request_reads(),
        reads + 1,
        "the inbox was read again"
    );
    assert!(me.dm_ids().is_empty());

    // The same for an accept of a request decided elsewhere: no DM appears.
    let b = server.add_dm_request(ME, 23, "b");
    me.until_requests(&[b, keep]).await;
    server.decide_request_quietly(ME, b, RequestDecision::Delete);
    assert_eq!(
        me.h.accept_dm_request(me.sid, rid(b)).await,
        Err(DmError::Stale)
    );
    me.until_requests(&[keep]).await;
    assert!(me.dm_ids().is_empty());
}

/// The frame arrived first: the row is gone, a late decision (a stale
/// button) answers cleanly, makes no accept call and the row stays gone.
#[tokio::test(start_paused = true)]
async fn a_decision_after_the_frame_removed_the_request_answers_cleanly() {
    let server = FakeServer::new();
    let a = server.add_dm_request(ME, 21, "a");
    let keep = server.add_dm_request(ME, 22, "keep");
    let mut me = User::join(&server, ME).await;
    me.until_requests(&[keep, a]).await;

    server.decide_request_elsewhere(ME, a, RequestDecision::Ignore);
    me.until_requests(&[keep]).await;

    // An accept needs the held row (it names the DM): answered without a call.
    assert_eq!(
        me.h.accept_dm_request(me.sid, rid(a)).await,
        Err(DmError::Stale)
    );
    assert!(server.request_calls().is_empty());
    // The others go to the server, which says 409.
    assert_eq!(
        me.h.delete_dm_request(me.sid, rid(a)).await,
        Err(DmError::Stale)
    );
    assert_eq!(
        me.h.block_dm_request(me.sid, rid(a)).await,
        Err(DmError::Stale)
    );
    // An id the server never had is 404, also stale.
    assert_eq!(
        me.h.ignore_dm_request(me.sid, rid(9_999)).await,
        Err(DmError::Stale)
    );
    settle().await;
    assert_eq!(me.requests(), vec![keep]);
    assert!(me.dm_ids().is_empty());
    assert!(server.blocked().is_empty(), "a refused block blocks nobody");
}
