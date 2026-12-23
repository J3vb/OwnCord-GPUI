//! DM privacy and blocked users end to end: each call reaches the fake
//! server's store through the session and its answer comes back typed. The
//! session reaches the fake server in memory under paused tokio time (G-120).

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

use owncord_client::{Client, ClientHandle, ClientTimings, ConnectParams, DmPrivacy, PrivacyError};
use owncord_core::{ConnectionState, DeltaView};
use owncord_proto::{RestErrorCode, SessionId, UserId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;
use tokio::time::Instant;

const A: &str = "device-a";

fn uid(n: i64) -> UserId {
    UserId::new(n).unwrap()
}

fn params(server: &FakeServer) -> ConnectParams {
    ConnectParams {
        profile: format!("fake/{A}"),
        token: SecretString::from(A),
        connector: Arc::new(MemConnector::new(server.clone())),
        history: server.history(),
        dms: server.dms(),
        assets: server.assets(),
        warm: None,
        search: server.search(),
        profile_source: server.profile(),
        privacy_source: server.privacy(),
        channels_source: server.channel_routes(),
        uploads: server.uploads(),
        config: owncord_core::SessionConfig::default(),
        clock: Arc::new(ManualClock::new(1_800_000_000_000)),
        identity_public_key: None,
        first_sign_in: false,
        leave_owed: false,
        account: None,
        server: None,
        media: None,
    }
}

async fn connect(server: &FakeServer) -> (Client, ClientHandle, SessionId) {
    let (tx, rx) = output_channel();
    let engine = Arc::new(FakeVoiceEngine::new(tx));
    let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
    let h = client.handle();
    let sid = h.connect(params(server)).await.unwrap();
    let st = h.connection_state(sid).unwrap();
    let end = Instant::now() + Duration::from_secs(120);
    while !matches!(*st.borrow(), ConnectionState::Connected { .. }) {
        assert!(Instant::now() < end, "timed out waiting for connected");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // The session reads the block list by itself at every connection: past
    // it, the calls and refusals below are the tests' own.
    until("the first block list read", || {
        server.privacy_calls().iter().any(|c| c == LIST)
    })
    .await;
    (client, h, sid)
}

const LIST: &str = "GET /api/v1/blocks";

async fn until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// The session's own block list, as its deltas say it.
struct Held {
    h: ClientHandle,
    view: DeltaView,
}

impl Held {
    fn new(h: &ClientHandle) -> Self {
        let (h, view) = (h.clone(), DeltaView::default());
        Self { h, view }
    }

    fn now(&mut self) -> Vec<i64> {
        let groups = self.h.deltas().take_all();
        self.view.apply_all(groups.iter());
        self.view.blocks.iter().map(|u| u.get()).collect()
    }

    async fn until(&mut self, ids: &[i64]) {
        let end = Instant::now() + Duration::from_secs(120);
        while self.now() != ids {
            assert!(Instant::now() < end, "{ids:?}, not {:?}", self.now());
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// The list still reads `ids` once everything under way has landed.
    async fn stays(&mut self, ids: &[i64]) {
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(self.now(), ids);
    }
}

/// The switches start on, a set returns the stored values and a later get
/// reads them back.
#[tokio::test(start_paused = true)]
async fn dm_privacy_round_trips() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, sid) = connect(&server).await;
    let on = DmPrivacy {
        allow_member_dms: true,
        message_requests: true,
    };
    assert_eq!(h.dm_privacy(sid).await.unwrap(), on);

    let off = DmPrivacy {
        allow_member_dms: false,
        message_requests: true,
    };
    assert_eq!(h.set_dm_privacy(sid, off).await.unwrap(), off);
    assert_eq!(server.stored_dm_privacy(), off);
    assert_eq!(h.dm_privacy(sid).await.unwrap(), off);
    assert_eq!(
        server.privacy_calls(),
        [
            LIST,
            "GET /api/v1/users/me/privacy",
            "PUT /api/v1/users/me/privacy",
            "GET /api/v1/users/me/privacy"
        ]
    );
}

/// The block list is read in the server's order and an unblock removes one.
#[tokio::test(start_paused = true)]
async fn blocked_users_list_and_unblock() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    server.set_blocked(&[uid(9), uid(3), uid(5)]);
    let (_client, h, sid) = connect(&server).await;
    assert_eq!(
        h.blocked_users(sid).await.unwrap(),
        vec![uid(9), uid(3), uid(5)]
    );
    h.unblock(sid, uid(3)).await.unwrap();
    assert_eq!(server.blocked(), vec![uid(9), uid(5)]);
    // Not blocked: a no-op that still succeeds.
    h.unblock(sid, uid(3)).await.unwrap();
    assert_eq!(h.blocked_users(sid).await.unwrap(), vec![uid(9), uid(5)]);
    assert!(
        server
            .privacy_calls()
            .contains(&"DELETE /api/v1/blocks/3".to_owned())
    );
}

/// A refusal maps to the typed error, changes nothing, and the next call
/// goes through.
#[tokio::test(start_paused = true)]
async fn refusals_map_to_typed_errors_and_change_nothing() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    server.set_blocked(&[uid(4)]);
    let (_client, h, sid) = connect(&server).await;
    let off = DmPrivacy {
        allow_member_dms: false,
        message_requests: false,
    };

    server.fail_next_privacy(429, Some(RestErrorCode::RateLimited));
    assert_eq!(
        h.set_dm_privacy(sid, off).await,
        Err(PrivacyError::RateLimited)
    );
    assert_ne!(server.stored_dm_privacy(), off);

    server.fail_next_privacy(502, None);
    assert_eq!(h.dm_privacy(sid).await, Err(PrivacyError::Failed));

    server.fail_next_privacy(404, None);
    assert_eq!(h.blocked_users(sid).await, Err(PrivacyError::Unavailable));

    server.fail_next_privacy(429, None);
    assert_eq!(h.unblock(sid, uid(4)).await, Err(PrivacyError::RateLimited));
    assert_eq!(server.blocked(), vec![uid(4)]);

    assert_eq!(h.set_dm_privacy(sid, off).await.unwrap(), off);
    h.unblock(sid, uid(4)).await.unwrap();
    assert!(server.blocked().is_empty());
}

/// A call on a session that is gone is a client error, not a hang.
#[tokio::test(start_paused = true)]
async fn an_unknown_session_is_a_client_error() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, _sid) = connect(&server).await;
    let gone = SessionId::new(9_999).unwrap();
    assert!(matches!(
        h.dm_privacy(gone).await,
        Err(PrivacyError::Client(_))
    ));
}

/// The session holds the list from its connection on, and a block or an
/// unblock moves it by the time the call answers.
#[tokio::test(start_paused = true)]
async fn the_session_holds_the_block_list() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    server.set_blocked(&[uid(9), uid(3)]);
    let (_client, h, sid) = connect(&server).await;
    let mut held = Held::new(&h);
    held.until(&[3, 9]).await;

    h.block(sid, uid(5)).await.unwrap();
    assert_eq!(held.now(), [3, 5, 9]);
    assert_eq!(server.blocked(), vec![uid(9), uid(3), uid(5)]);
    h.unblock(sid, uid(9)).await.unwrap();
    assert_eq!(held.now(), [3, 5]);

    // A refused block changes nothing.
    server.fail_next_privacy(429, Some(RestErrorCode::RateLimited));
    assert_eq!(h.block(sid, uid(4)).await, Err(PrivacyError::RateLimited));
    held.stays(&[3, 5]).await;
}

/// Edge case (a): a read that took its snapshot before a block and an
/// unblock, and lands after them, does not undo them.
#[tokio::test(start_paused = true)]
async fn a_late_read_does_not_undo_a_block_or_an_unblock() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    server.set_blocked(&[uid(3), uid(8)]);
    server.hold_next_block_reads(1);
    let (_client, h, sid) = connect(&server).await;
    until("the read parks", || server.block_reads_waiting() == 1).await;
    let mut held = Held::new(&h);

    h.block(sid, uid(5)).await.unwrap();
    h.unblock(sid, uid(3)).await.unwrap();
    assert_eq!(held.now(), [5]);
    server.release_block_reads();
    held.until(&[5, 8]).await;
    held.stays(&[5, 8]).await;
}

/// Edge case (b): a connection that drops keeps the list, and the next one
/// takes in what another device changed meanwhile, also when its first try
/// at the read fails.
#[tokio::test(start_paused = true)]
async fn a_reconnect_reads_the_list_again() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    server.set_blocked(&[uid(3)]);
    let (_client, h, _sid) = connect(&server).await;
    let mut held = Held::new(&h);
    held.until(&[3]).await;

    server.set_blocked(&[uid(6)]);
    server.fail_next_privacy(503, None);
    server.cut_token(A);
    assert_eq!(held.now(), [3], "kept while the connection is down");
    held.until(&[6]).await;
}
