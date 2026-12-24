//! Saved servers: moving, removing, logging out and importing.

use super::*;

/// The Edit Server dialog's address of another server: the username goes
/// along, the password saved for the old one does not, and is removed.
#[gpui::test]
fn a_server_moved_to_another_address_starts_anew(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
    );
    let b = s.backend.clone();
    assert!(run(cx, |cx| b.sign_in(remembering(true), cx)).is_ok());
    let old = s.backend.saved_servers().remove(0);
    assert!(old.remembered.is_some() && old.auto_login);

    let edit = |cx: &mut TestAppContext, key: &str, name: &str, address: &str| {
        cx.update(|cx| s.backend.edit_server(key, name, address, cx))
    };
    let same = edit(cx, &old.key, "Friends", &old.address).unwrap();
    assert_eq!(same, old.key);
    let named = s.backend.saved_servers().remove(0);
    assert_eq!(named.shown_name(), "Friends");
    assert_eq!(named.remembered, old.remembered, "a new name keeps it all");

    let new = edit(cx, &old.key, "Friends", "other.example").unwrap();
    assert_ne!(new, old.key);
    wait_for(cx, |_| !s.steps.forgotten.lock().unwrap().is_empty());
    let forgotten = s.steps.forgotten.lock().unwrap().clone();
    assert_eq!(forgotten, [(old.key.clone(), vec![7])]);
    let saved = s.backend.saved_servers();
    assert_eq!(saved.len(), 1);
    assert_eq!(
        (saved[0].key.as_str(), saved[0].username.as_str()),
        (new.as_str(), "me")
    );
    assert!(saved[0].accounts.is_empty() && saved[0].remembered.is_none());
    assert!(!saved[0].auto_login);
}

#[gpui::test]
fn removing_a_saved_server_clears_its_accounts(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
    );
    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.sign_in(request(), cx)),
        Ok(BackendStep::Connected(_))
    ));
    let saved = s.backend.saved_servers();
    assert_eq!(saved.len(), 1);
    let key = saved[0].key.clone();
    assert_eq!(saved[0].accounts, [UserId::new(7).unwrap()]);

    let b = s.backend.clone();
    cx.update(|cx| b.forget_server(&key, cx));
    let end = Instant::now() + Duration::from_secs(10);
    let (_tx, rx) = sync_channel::<()>(1);
    while s.steps.forgotten.lock().unwrap().is_empty() {
        assert!(Instant::now() < end, "the keychain step did not run");
        cx.run_until_parked();
        let _ = rx.recv_timeout(Duration::from_millis(5));
    }
    assert_eq!(*s.steps.forgotten.lock().unwrap(), [(key, vec![7])]);
    assert!(s.backend.saved_servers().is_empty());
    assert!(s.backend.client.live_sign_ins() == 0);
}

/// Log out forgets this account's saved password and Auto connect
/// and ends the session; edge case: a second press (the session is no
/// longer live) changes nothing.
#[gpui::test]
fn log_out_forgets_the_saved_sign_in_once(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
    );
    let key = s.backend.profiles.add("", "chat.example").unwrap();
    let b = s.backend.clone();
    let Ok(BackendStep::Connected(info)) = run(cx, |cx| b.sign_in(remembering(true), cx)) else {
        panic!("not connected");
    };
    let saved = s.backend.saved_servers();
    assert_eq!(saved[0].remembered, UserId::new(7));
    assert!(saved[0].auto_login);
    let b = s.backend.clone();
    cx.update(|cx| b.log_out(info.session, cx));
    let saved = s.backend.saved_servers();
    assert_eq!(saved[0].key, key);
    assert_eq!(saved[0].remembered, None);
    assert!(!saved[0].auto_login);
    assert!(s.backend.client.live_sign_ins() == 0);
    // The server stays in the list; a second press finds nothing.
    s.backend
        .profiles
        .set_login(&key, UserId::new(7), true)
        .unwrap();
    let b = s.backend.clone();
    cx.update(|cx| b.log_out(info.session, cx));
    assert_eq!(s.backend.saved_servers()[0].remembered, UserId::new(7));
    cx.run_until_parked();
}

/// Edge case: another account's saved password for the same server is
/// not this log out's to forget.
#[gpui::test]
fn log_out_keeps_another_accounts_saved_sign_in(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
    );
    let key = s.backend.profiles.add("", "chat.example").unwrap();
    let b = s.backend.clone();
    let Ok(BackendStep::Connected(info)) = run(cx, |cx| b.sign_in(remembering(true), cx)) else {
        panic!("not connected");
    };
    s.backend
        .profiles
        .set_login(&key, UserId::new(9), true)
        .unwrap();
    let b = s.backend.clone();
    cx.update(|cx| b.log_out(info.session, cx));
    let saved = s.backend.saved_servers();
    assert_eq!(saved[0].remembered, UserId::new(9));
    assert!(saved[0].auto_login);
    assert!(s.backend.client.live_sign_ins() == 0);
    cx.run_until_parked();
}

#[gpui::test]
fn a_deleted_account_leaves_its_server_and_says_so_once(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::SignedIn, Password::Fail], vec![Connect::Ok]),
    );
    let b = s.backend.clone();
    let step = run(cx, |cx| b.sign_in(remembering(true), cx));
    let Ok(BackendStep::Connected(info)) = step else {
        panic!("not connected");
    };
    let hooks = b.account_hooks(info.session).unwrap();
    assert!(!b.account_deleted());
    finish(cx, &b, async move { hooks.deleted().await });
    assert!(b.account_deleted());
    let saved = b.saved_servers().remove(0);
    assert_eq!((saved.remembered, saved.auto_login), (None, false));
    assert!(saved.username.is_empty() && saved.accounts.is_empty());
    let forgotten = s.steps.forgotten.lock().unwrap().clone();
    assert_eq!(forgotten, [("chat.example".to_owned(), vec![7])]);
    let _ = run(cx, |cx| b.sign_in(request(), cx));
    assert!(!b.account_deleted(), "the next attempt clears it");
}

/// Closing a server's session keeps the server and its sign-in; removing
/// the server takes both away.
#[gpui::test]
fn a_closed_server_stays_saved_and_a_removed_one_goes(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(
            vec![Password::SignedIn, Password::SignedIn],
            vec![Connect::Ok, Connect::Next],
        ),
    );
    let key = s.backend.profiles.add("", "chat.example").unwrap();
    let session = SessionId::new(1).unwrap();
    let sign_in = |cx: &mut TestAppContext| {
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(remembering(true), cx)).is_ok());
    };
    sign_in(cx);
    cx.update(|cx| s.backend.close_server(session, cx));
    cx.run_until_parked();
    assert!(s.backend.client.live_sign_ins() == 0);
    assert_eq!(s.backend.saved_servers()[0].remembered, UserId::new(7));
    assert_eq!(kept(&s), [((key, 7), "password".to_owned())]);

    sign_in(cx);
    let session = SessionId::new(2).unwrap();
    cx.update(|cx| s.backend.remove_server(session, cx));
    cx.run_until_parked();
    assert!(s.backend.client.live_sign_ins() == 0);
    assert!(s.backend.saved_servers().is_empty());
}

#[test]
fn import_rows_mark_each_offered_server() {
    let server = |key: &str| SavedServer {
        key: key.into(),
        address: key.into(),
        name: key.into(),
        username: String::new(),
        last_connected: None,
        accounts: Vec::new(),
        unremoved: Vec::new(),
        remembered: None,
        auto_login: false,
        external_content: None,
        own_name: String::new(),
        icon: None,
        epoch: None,
    };
    let offered = [server("a"), server("b"), server("c")];
    let done = import_rows(&offered, &["a".into()], &["b".into()]);
    let states: Vec<_> = done
        .rows
        .iter()
        .map(|(s, st)| (s.key.to_string(), *st))
        .collect();
    assert_eq!(
        states,
        vec![
            ("a".into(), ImportRowState::AlreadyHere),
            ("b".into(), ImportRowState::Imported),
            ("c".into(), ImportRowState::Skipped),
        ]
    );
    assert_eq!(done.count(ImportRowState::Imported), 1);
}

#[test]
fn only_pin_issues_mark_the_import_short() {
    assert!(!pins_missed(&[]));
    assert!(!pins_missed(&[(
        ImportPart::Servers,
        ImportIssue::Unreadable
    )]));
    assert!(pins_missed(&[(
        ImportPart::CertPins,
        ImportIssue::Unreadable
    )]));
    assert!(pins_missed(&[(
        ImportPart::PeerPins,
        ImportIssue::NotSaved
    )]));
}
