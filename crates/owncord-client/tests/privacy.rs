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
use owncord_core::ConnectionState;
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
    (client, h, sid)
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
