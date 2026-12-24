//! The remembered password: when it is kept, sent and forgotten.

use super::*;

/// The password was to be remembered and could not be saved: the token
/// does not stay in the keychain either.
#[gpui::test]
fn a_password_that_is_not_saved_leaves_no_token_behind(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
    );
    *s.steps.locked.lock().unwrap() = true;
    let b = s.backend.clone();
    assert!(run(cx, |cx| b.sign_in(remembering(false), cx)).is_ok());
    let key = s.backend.saved_servers()[0].key.clone();
    assert_eq!(*s.steps.run_only.lock().unwrap(), [(key, 7)]);
}

/// The remembered password follows a password change, unless a log out
/// came first: then the new one must not stay behind.
#[gpui::test]
fn a_new_password_is_remembered_until_a_log_out(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
    );
    let b = s.backend.clone();
    let step = run(cx, |cx| b.sign_in(remembering(true), cx));
    let Ok(BackendStep::Connected(info)) = step else {
        panic!("not connected");
    };
    let hooks = b.account_hooks(info.session).unwrap();
    let h = Arc::clone(&hooks);
    finish(cx, &b, async move {
        h.password_changed(&SecretString::from("changed")).await;
        h.username_changed("me.too").await;
    });
    let passwords: Vec<_> = kept(&s).into_iter().map(|(_, p)| p).collect();
    assert_eq!(passwords, ["changed"]);
    let saved = b.saved_servers().remove(0);
    assert_eq!(
        (saved.username.as_str(), saved.auto_login),
        ("me.too", true)
    );

    finish(cx, &b, async move {
        // Signing out everywhere ends this sign-in as a log out does.
        hooks.signed_out().await;
        hooks.password_changed(&SecretString::from("late")).await;
    });
    assert_eq!(b.saved_servers()[0].remembered, None);
    assert!(kept(&s).iter().all(|(_, p)| p != "late"));
    assert!(b.account_hooks(info.session).is_none());
}

/// Remember password keeps the password only once the session started,
/// a later sign-in can use it without typing, and clearing the tick box
/// forgets it. Auto connect is handed out once per run.
#[gpui::test]
fn a_remembered_password_signs_in_until_the_box_is_cleared(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(
            vec![
                Password::Totp,
                Password::SignedIn,
                Password::SignedIn,
                Password::SignedIn,
            ],
            vec![Connect::Fail, Connect::Ok, Connect::Ok, Connect::Ok],
        ),
    );
    let key = s.backend.profiles.add("", "chat.example").unwrap();
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.sign_in(remembering(true), cx)),
        Ok(BackendStep::NeedsTotp)
    );
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.verify_totp(SecretString::from("123456"), cx)),
        Ok(BackendStep::NotConnected(FailureKind::Session))
    );
    assert!(kept(&s).is_empty(), "no session, nothing remembered");
    assert!(nothing_pending(&s.backend));
    assert!(s.backend.launch_servers().is_empty());

    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.sign_in(remembering(true), cx)),
        Ok(BackendStep::Connected(_))
    ));
    assert_eq!(kept(&s), [((key, 7), "password".to_owned())]);
    let saved = s.backend.saved_servers();
    assert_eq!(saved[0].remembered, UserId::new(7));
    assert!(saved[0].auto_login);
    assert!(
        nothing_pending(&s.backend),
        "the password left with the session"
    );

    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.sign_in(saved_request(), cx)),
        Ok(BackendStep::Connected(_))
    ));
    assert_eq!(
        s.steps.typed.lock().unwrap().last().map(String::as_str),
        Some("password"),
        "the saved password was sent"
    );
    assert!(
        !s.backend.saved_servers()[0].auto_login,
        "Auto connect was not ticked this time"
    );

    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.sign_in(request(), cx)),
        Ok(BackendStep::Connected(_))
    ));
    assert!(kept(&s).is_empty(), "a cleared box forgets the password");
    assert_eq!(s.backend.saved_servers()[0].remembered, None);
}

/// A saved password that is gone fails the sign-in without sending
/// anything and stops the server claiming one; the launch sign-in is
/// handed out once.
#[gpui::test]
fn a_missing_saved_password_asks_for_it(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(vec![], vec![]));
    let key = s.backend.profiles.add("", "chat.example").unwrap();
    s.backend
        .profiles
        .remember(&key, "chat.example", "me", UserId::new(7), 0)
        .unwrap();
    s.backend
        .profiles
        .set_login(&key, UserId::new(7), true)
        .unwrap();
    assert_eq!(s.backend.launch_servers(), std::slice::from_ref(&key));
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.sign_in(saved_request(), cx)),
        Err(FailureKind::SavedPasswordGone.into())
    );
    assert!(s.steps.typed.lock().unwrap().is_empty());
    let saved = s.backend.saved_servers();
    assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
}

/// A failed password step with Remember ticked keeps nothing; a saved
/// password the server refuses is forgotten so no later launch sends
/// it again; a keyring that does not answer changes nothing.
#[gpui::test]
fn refused_or_unreadable_saved_passwords(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(
            vec![Password::Fail, Password::SignedIn, Password::Refused],
            vec![Connect::Ok],
        ),
    );
    s.backend.profiles.add("", "chat.example").unwrap();
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.sign_in(remembering(true), cx)),
        Err(FailureKind::Session.into())
    );
    assert!(
        nothing_pending(&s.backend),
        "the password left with the failure"
    );

    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.sign_in(remembering(true), cx)),
        Ok(BackendStep::Connected(_))
    ));
    *s.steps.locked.lock().unwrap() = true;
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.sign_in(saved_request(), cx)),
        Err(FailureKind::Keychain.into())
    );
    let saved = s.backend.saved_servers();
    assert_eq!(
        (saved[0].remembered, saved[0].auto_login),
        (UserId::new(7), true)
    );
    assert_eq!(kept(&s).len(), 1, "a locked keyring keeps the password");

    *s.steps.locked.lock().unwrap() = false;
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.sign_in(saved_request(), cx)),
        Err(FailureKind::SavedPasswordGone.into())
    );
    assert!(kept(&s).is_empty(), "a refused password is forgotten");
    let saved = s.backend.saved_servers();
    assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
    assert!(nothing_pending(&s.backend));
    assert!(s.backend.launch_servers().is_empty());
}
