//! Saving the profile end to end: the client checks the fields, the session
//! sends the user's own username, and the new values reach the member row
//! through the server's `user_update`. The session reaches the fake server
//! in memory under paused tokio time (G-120).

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

use owncord_client::{
    Client, ClientHandle, ClientTimings, ConnectParams, PrivacyError, ProfileEditError,
    ProfileFieldErrors,
};
use owncord_core::{ConnectionState, DeltaView, ProfileChanges, SessionConfig};
use owncord_proto::{RestErrorCode, SessionId, UserId};
use owncord_testserver::{FakeServer, ManualClock, MemConnector};
use owncord_text::profile_input::{AboutError, BannerColorError, DisplayNameError};
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;
use serde_json::json;
use tokio::time::Instant;

const A: &str = "device-a";

fn me() -> UserId {
    UserId::new(7).unwrap()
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
        config: SessionConfig::default(),
        clock: Arc::new(ManualClock::new(1_800_000_000_000)),
        identity_public_key: None,
        first_sign_in: false,
        leave_owed: false,
        account: None,
        server: None,
        media: None,
    }
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// A connected session whose member list holds the signed-in user "me".
async fn connect(server: &FakeServer) -> (Client, ClientHandle, SessionId, DeltaView) {
    let (tx, rx) = output_channel();
    let engine = Arc::new(FakeVoiceEngine::new(tx));
    let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
    let h = client.handle();
    let sid = h.connect(params(server)).await.unwrap();
    let st = h.connection_state(sid).unwrap();
    until("connected", || {
        matches!(*st.borrow(), ConnectionState::Connected { .. })
    })
    .await;
    server.broadcast(
        "member_join",
        json!({"user": {"id": 7, "username": "me", "role": "member", "role_ids": []},
               "status": "online"}),
    );
    let mut view = DeltaView::default();
    view_until(&h, &mut view, "own member row", |v| {
        v.members.contains_key(&me())
    })
    .await;
    (client, h, sid, view)
}

async fn view_until(
    h: &ClientHandle,
    view: &mut DeltaView,
    what: &str,
    done: impl Fn(&DeltaView) -> bool,
) {
    let end = Instant::now() + Duration::from_secs(120);
    loop {
        let groups = h.deltas().take_all();
        view.apply_all(groups.iter());
        if done(view) {
            return;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn changes(name: &str, about: &str, color: &str) -> ProfileChanges {
    ProfileChanges {
        display_name: Some(name.into()),
        about: Some(about.into()),
        banner_color: Some(color.into()),
    }
}

/// A save changes the member row of the user through the broadcast, sends
/// the username unchanged, and a later save of one field leaves the others.
#[tokio::test(start_paused = true)]
async fn a_save_reaches_the_member_row_through_the_broadcast() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, sid, mut view) = connect(&server).await;

    h.update_profile(sid, changes("  Ann   Lee ", " Hello\nthere ", "#ABCDEF"))
        .await
        .unwrap();
    view_until(&h, &mut view, "updated row", |v| {
        v.members
            .get(&me())
            .is_some_and(|m| m.banner_color.is_some())
    })
    .await;
    let row = &view.members[&me()];
    assert_eq!(&*row.name, "Ann Lee");
    assert_eq!(row.display_name.as_deref(), Some("Ann Lee"));
    assert_eq!(row.about.as_deref(), Some("Hello\nthere"));
    assert_eq!(row.banner_color.as_deref(), Some("#abcdef"));
    assert_eq!(&*row.username, "me");
    assert_eq!(
        server.profile_saves(),
        vec![json!({"username": "me", "display_name": "Ann Lee",
                    "about": "Hello\nthere", "banner_color": "#abcdef"})]
    );

    // Only the about text, cleared: the rest stays, and the other fields are
    // not in the request.
    h.update_profile(
        sid,
        ProfileChanges {
            about: Some(String::new()),
            ..ProfileChanges::default()
        },
    )
    .await
    .unwrap();
    view_until(&h, &mut view, "cleared about", |v| {
        v.members.get(&me()).is_some_and(|m| m.about.is_none())
    })
    .await;
    let row = &view.members[&me()];
    assert_eq!(&*row.name, "Ann Lee");
    assert_eq!(row.banner_color.as_deref(), Some("#abcdef"));
    assert_eq!(
        server.profile_saves().last(),
        Some(&json!({"username": "me", "about": ""}))
    );
    h.shutdown().await;
}

/// An invalid field refuses the whole save before any request, naming each
/// wrong field.
#[tokio::test(start_paused = true)]
async fn an_invalid_value_is_refused_without_a_request() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, sid, _view) = connect(&server).await;

    let err = h
        .update_profile(sid, changes(&"x".repeat(33), &"y".repeat(301), "red"))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        ProfileEditError::Invalid(ProfileFieldErrors {
            display_name: Some(DisplayNameError::TooLong),
            about: Some(AboutError::TooLong),
            banner_color: Some(BannerColorError::Malformed),
        })
    );
    assert!(server.profile_saves().is_empty());

    // One bad field spoils the save: the good ones are not sent either.
    let err = h
        .update_profile(sid, changes("Ann", "ok", "#12"))
        .await
        .unwrap_err();
    assert!(matches!(err, ProfileEditError::Invalid(_)));
    assert!(server.profile_saves().is_empty());
    h.shutdown().await;
}

/// A timeout, a rate limit and a refusal each surface as their own error,
/// and nothing changes in the member row.
#[tokio::test(start_paused = true)]
async fn refusals_surface_as_their_errors_and_change_nothing() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, sid, mut view) = connect(&server).await;

    server.fail_next_profile(403, Some(RestErrorCode::TimedOut));
    assert_eq!(
        h.update_profile(sid, changes("Ann", "", "")).await,
        Err(ProfileEditError::TimedOut)
    );
    server.fail_next_profile(429, Some(RestErrorCode::RateLimited));
    assert_eq!(
        h.update_profile(sid, changes("Ann", "", "")).await,
        Err(ProfileEditError::RateLimited)
    );
    server.fail_next_profile(503, None);
    assert_eq!(
        h.update_profile(sid, changes("Ann", "", "")).await,
        Err(ProfileEditError::Failed)
    );
    assert!(server.profile_saves().is_empty());
    tokio::time::sleep(Duration::from_millis(50)).await;
    view.apply_all(h.deltas().take_all().iter());
    assert!(view.members[&me()].display_name.is_none());

    // The next save goes through.
    h.update_profile(sid, changes("Ann", "", "")).await.unwrap();
    assert_eq!(server.profile_saves().len(), 1);
    h.shutdown().await;
}

/// A save with nothing to change sends no request, and a session that does
/// not know the user's own row yet says so rather than guessing a name.
#[tokio::test(start_paused = true)]
async fn nothing_to_save_sends_nothing_and_an_unknown_self_is_unavailable() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (tx, rx) = output_channel();
    let engine = Arc::new(FakeVoiceEngine::new(tx));
    let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
    let h = client.handle();
    let sid = h.connect(params(&server)).await.unwrap();
    let st = h.connection_state(sid).unwrap();
    until("connected", || {
        matches!(*st.borrow(), ConnectionState::Connected { .. })
    })
    .await;

    // No `member_join` for the user yet.
    assert_eq!(
        h.update_profile(sid, changes("Ann", "", "")).await,
        Err(ProfileEditError::Unavailable)
    );
    assert_eq!(
        h.update_profile(sid, ProfileChanges::default()).await,
        Ok(())
    );
    assert!(server.profile_saves().is_empty());
    h.shutdown().await;
}

/// A note is read, saved and deleted; a refusal leaves the stored one.
#[tokio::test(start_paused = true)]
async fn a_note_is_the_users_own_to_read_and_change() {
    let server = FakeServer::new();
    server.add_account(A, 7, "me");
    let (_client, h, sid, _view) = connect(&server).await;
    let bob = UserId::new(9).unwrap();

    assert_eq!(h.note(sid, bob).await.unwrap(), "");
    let saved = h.set_note(sid, bob, " met at the meetup ".into()).await;
    assert_eq!(saved.unwrap(), "met at the meetup");
    assert_eq!(h.note(sid, bob).await.unwrap(), "met at the meetup");

    server.fail_next_note(429);
    assert_eq!(
        h.set_note(sid, bob, "other".into()).await,
        Err(PrivacyError::RateLimited)
    );
    let long = "x".repeat(owncord_client::MAX_NOTE_CHARS + 1);
    assert_eq!(
        h.set_note(sid, bob, long).await,
        Err(PrivacyError::Rejected)
    );
    assert_eq!(server.stored_note(9), "met at the meetup");

    assert_eq!(h.set_note(sid, bob, String::new()).await.unwrap(), "");
    assert_eq!(server.stored_note(9), "");
}
