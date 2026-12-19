//! Message search end to end: the client runs a search on a session's
//! server, pages newest first with the server's cursor, and reports
//! failures by kind. The session reaches the fake server in memory under
//! paused tokio time (G-120).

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

use owncord_client::types::{SearchFailure, SearchRequest, SearchSort};
use owncord_client::{Client, ClientError, ClientHandle, ClientTimings, ConnectParams};
use owncord_core::{ConnectionState, SessionConfig};
use owncord_proto::{ChannelId, SessionId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;
use tokio::time::Instant;

const A: &str = "device-a";

fn params(server: &FakeServer) -> ConnectParams {
    ConnectParams::over_connector(
        format!("fake/{A}"),
        Arc::new(MemConnector::new(server.clone())),
        server.history(),
        SecretString::from(A),
    )
    .with_search(server.search())
}

async fn connect(server: &FakeServer) -> (Client, ClientHandle, SessionId) {
    let (tx, rx) = output_channel();
    let engine = Arc::new(FakeVoiceEngine::new(tx));
    let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
    let h = client.handle();
    let mut p = params(server);
    p.config = SessionConfig::default();
    p.clock = Arc::new(ManualClock::new(1_800_000_000_000));
    let sid = h.connect(p).await.unwrap();
    let st = h.connection_state(sid).unwrap();
    let end = Instant::now() + Duration::from_secs(120);
    while !matches!(*st.borrow(), ConnectionState::Connected { .. }) {
        assert!(Instant::now() < end, "timed out connecting");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    (client, h, sid)
}

fn req(q: &str) -> SearchRequest {
    SearchRequest {
        tz: None,
        ..SearchRequest::new(q)
    }
}

/// Edge case 2: a filter-only search pages newest first with the server's
/// cursor, keeping its filters and scope, without repeating a hit.
#[tokio::test(start_paused = true)]
async fn a_filter_search_pages_with_the_cursor() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    for i in 0..70 {
        server.post(1, 9, &format!("release {i}"));
        server.post(2, 9, "elsewhere");
        server.post(1, 8, "someone else");
    }
    let (_client, h, sid) = connect(&server).await;

    let mut first = req("from:user9");
    first.channel = ChannelId::new(1);
    let page1 = h.search(sid, first.clone()).unwrap().await.unwrap();
    assert_eq!(page1.results.len(), 50);
    assert!(page1.results.iter().all(|r| r.channel_id.get() == 1));
    assert!(
        page1
            .results
            .windows(2)
            .all(|w| w[0].message_id > w[1].message_id)
    );
    let cursor = page1.next_before.expect("a filter-only search pages");

    let next = first.next_page(cursor);
    assert_eq!(next.sort, SearchSort::Recent);
    let page2 = h.search(sid, next).unwrap().await.unwrap();
    assert_eq!(page2.results.len(), 20);
    assert!(page2.next_before.is_none());
    assert!(page2.results.iter().all(|r| r.message_id < cursor));

    let paths = server.searches();
    assert_eq!(paths.len(), 2);
    assert!(
        paths[1].contains("q=from%3Auser9&channel_id=1"),
        "{}",
        paths[1]
    );
    assert!(paths[1].contains(&format!("sort=recent&before={cursor}")));
}

#[tokio::test(start_paused = true)]
async fn words_match_and_failures_come_back_by_kind() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    server.post(1, 9, "Ship the DEPLOY today");
    server.post(2, 9, "nothing here");
    let (_client, h, sid) = connect(&server).await;

    let page = h.search(sid, req("deploy")).unwrap().await.unwrap();
    assert_eq!(page.results.len(), 1);
    assert_eq!(page.results[0].channel_name, "general");
    assert!(page.next_before.is_none());

    server.script(|s| s.search_status = Some(429));
    let err = h.search(sid, req("deploy")).unwrap().await.unwrap_err();
    assert_eq!(err, SearchFailure::RateLimited);
    server.script(|s| s.search_status = Some(400));
    let err = h
        .search(sid, req("before:nope"))
        .unwrap()
        .await
        .unwrap_err();
    assert_eq!(err, SearchFailure::BadQuery);

    let gone = SessionId::new(999).unwrap();
    assert!(matches!(
        h.search(gone, req("x")),
        Err(ClientError::NoSession)
    ));
}

#[tokio::test(start_paused = true)]
async fn a_refused_time_zone_is_dropped_once() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    server.post(1, 9, "deploy");
    let (_client, h, sid) = connect(&server).await;

    let mut with_zone = req("deploy");
    with_zone.tz = Some("Mars/Olympus".to_owned());
    server.script(|s| s.search_status = Some(400));
    let page = h.search(sid, with_zone).unwrap().await.unwrap();
    assert_eq!(page.results.len(), 1);
    let paths = server.searches();
    assert_eq!(paths.len(), 2);
    assert!(paths[0].contains("tz=Mars"));
    assert!(!paths[1].contains("tz="));

    // Without a zone a bad query is reported at once.
    server.script(|s| s.search_status = Some(400));
    let err = h.search(sid, req("x")).unwrap().await.unwrap_err();
    assert_eq!(err, SearchFailure::BadQuery);
    assert_eq!(server.searches().len(), 3);
}

#[tokio::test(start_paused = true)]
async fn quoted_and_empty_filters_read_like_the_server() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    server.post(1, 9, "hello there");
    let (_client, h, sid) = connect(&server).await;
    let page = h
        .search(sid, req(r#"from:"user9" hello in:"#))
        .unwrap()
        .await
        .unwrap();
    assert_eq!(page.results.len(), 1);
    let page = h
        .search(sid, req(r#"from:"user8" hello"#))
        .unwrap()
        .await
        .unwrap();
    assert!(page.results.is_empty());
}
