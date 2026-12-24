//! Signing in: retries, codes, registering, recovering and cancelling.

use super::*;

/// The code was accepted but the session did not start: the result
/// says so (the screen returns to the form) and nothing stays pending,
/// so no further code is sent with a used challenge.
#[gpui::test]
fn a_session_that_does_not_start_after_the_code_starts_over(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::Totp], vec![Connect::Fail]),
    );
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.sign_in(request(), cx)),
        Ok(BackendStep::NeedsTotp)
    );
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.verify_totp(SecretString::from("123456"), cx)),
        Ok(BackendStep::NotConnected(FailureKind::Session))
    );
    assert!(nothing_pending(&s.backend));
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.verify_totp(SecretString::from("123456"), cx)),
        Err(FailureKind::Session.into())
    );
}

/// A busy server keeps the password to send it again; the retry signs
/// in, and abandoning the wait forgets it.
#[gpui::test]
fn a_busy_server_gets_the_same_sign_in_again(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(
            vec![Password::Busy, Password::SignedIn, Password::Busy],
            vec![Connect::Ok],
        ),
    );
    let busy = Ok(BackendStep::Busy(Some(Duration::from_secs(20))));
    let b = s.backend.clone();
    assert_eq!(run(cx, |cx| b.sign_in(request(), cx)), busy);
    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.retry_connect(cx)),
        Ok(BackendStep::Connected(_))
    ));
    assert_eq!(*s.steps.typed.lock().unwrap(), ["password", "password"]);
    assert!(nothing_pending(&s.backend));

    let b = s.backend.clone();
    assert_eq!(run(cx, |cx| b.sign_in(request(), cx)), busy);
    cx.update(|cx| s.backend.abandon(cx));
    assert!(nothing_pending(&s.backend));
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.retry_connect(cx)),
        Err(FailureKind::Session.into())
    );
    assert_eq!(s.steps.typed.lock().unwrap().len(), 3);
}

/// What a server says about itself with its health names its tab and its
/// row and gives them its icon; an icon it took away goes, and a server
/// removed while its icon was fetched gets none.
#[gpui::test]
fn a_server_gets_its_own_name_and_icon(cx: &mut TestAppContext) {
    const HASH: &str = "0123456789abcdef";
    let s = setup(cx, FakeSteps::new(vec![], vec![]));
    let key = s.backend.profiles.add("", "chat.example").unwrap();
    let servers = cx.update(|cx| {
        cx.new(|_| {
            let mut list = ServerList::new();
            list.signed_in(&key, &key, SessionId::new(1).unwrap());
            list
        })
    });
    let backend = s.backend.clone().naming(&servers);
    *s.steps.icon.lock().unwrap() =
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icon-32.png")).to_vec();
    let says = |icon: &str| {
        *s.steps.info.lock().unwrap() = Some(ServerInfo {
            name: "Friends".into(),
            icon: icon.into(),
            retention: (!icon.is_empty()).then_some(ServerRetention { messages_days: 30 }),
            ..ServerInfo::default()
        });
    };
    let kept = |cx: &mut TestAppContext| {
        cx.read_entity(&servers, |l, _| l.active().unwrap().retention_days)
    };
    let check = |cx: &mut TestAppContext| {
        cx.update(|cx| backend.check_health("chat.example", cx).detach());
    };
    let has = |cx: &mut TestAppContext| cx.update(|cx| ServerPictures::has(&key, HASH, cx));

    says(HASH);
    check(cx);
    wait_for(cx, has);
    let tab = cx.read_entity(&servers, |l, _| l.active().unwrap().name.to_string());
    assert_eq!(tab, "Friends");
    assert_eq!(kept(cx), Some(30), "how long it keeps messages");
    let row = backend.saved_servers().remove(0);
    assert_eq!(
        (row.shown_name(), row.icon.as_deref()),
        ("Friends", Some(HASH))
    );

    says("");
    check(cx);
    wait_for(cx, |cx| !has(cx));
    assert_eq!(backend.saved_servers()[0].icon, None);
    assert_eq!(kept(cx), None, "it no longer says");

    says(HASH);
    let info = s.steps.info.lock().unwrap().clone().unwrap();
    backend.learn("chat.example", &info, &mut cx.to_async());
    cx.update(|cx| backend.forget_server(&key, cx));
    let b = backend.clone();
    // Behind the fetch in the runtime.
    let _ = run(cx, |cx| b.look_up("chat.example", cx));
    assert!(!has(cx));
}

/// The user hears how many recovery codes are left, and that the password
/// they wanted remembered was not saved.
#[gpui::test]
fn a_sign_in_says_what_the_user_should_know(cx: &mut TestAppContext) {
    let steps = FakeSteps::new(
        vec![Password::SignedIn, Password::SignedIn],
        vec![Connect::Ok, Connect::Ok, Connect::Ok],
    );
    let s = setup(cx, steps);
    let notes = |cx: &mut TestAppContext, step: &dyn Fn(&mut App) -> StepTask| {
        let Ok(BackendStep::Connected(info)) = run(cx, |cx| step(cx)) else {
            panic!("not connected");
        };
        info.notes
    };
    let b = s.backend.clone();
    assert_eq!(notes(cx, &|cx| b.sign_in(remembering(false), cx)), []);
    *s.steps.locked.lock().unwrap() = true;
    assert_eq!(
        notes(cx, &|cx| b.sign_in(remembering(false), cx)),
        [feat_connect::SignInNote::PasswordNotSaved]
    );
    assert_eq!(b.saved_servers()[0].remembered, None);

    let target = s.steps.target("chat.example").unwrap();
    let signed = cx.foreground_executor().block_test(FakeSteps::signed());
    let signed = SignedIn {
        recovery_codes_remaining: Some(2),
        ..signed
    };
    b.sign_ins.newest_attempt().hold_signed_in(target, signed);
    assert_eq!(
        notes(cx, &|cx| b.retry_connect(cx)),
        [feat_connect::SignInNote::RecoveryCodesLeft(2)]
    );
}

/// The question about registrations keeps nothing, and a recovery
/// stopped by a certificate resumes as a recovery, forgets the password
/// saved before it and leaves nothing pending.
#[gpui::test]
fn a_recovery_resumes_after_the_certificate(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(vec![], vec![Connect::Ok]));
    s.steps
        .account
        .lock()
        .unwrap()
        .extend([Account::Ok, Account::Cert("AA"), Account::Ok]);
    let key = s.backend.profiles.add("", "chat.example").unwrap();
    s.backend
        .profiles
        .set_login(&key, UserId::new(7), true)
        .unwrap();
    s.steps
        .kept
        .lock()
        .unwrap()
        .insert((key, 7), "old password".to_owned());
    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.look_up("chat.example", cx)),
        Ok(BackendStep::Registrations(_))
    ));
    assert!(nothing_pending(&s.backend));

    let form = RecoverForm {
        address: "chat.example".to_owned(),
        username: "me".to_owned(),
        secret: SecretString::from("secret"),
        new_password: SecretString::from("new password"),
        keep: KeepChoice::default(),
    };
    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.recover(form, cx)),
        Ok(BackendStep::Certificate(_))
    ));
    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.trust_certificate("AA".into(), cx)),
        Ok(BackendStep::Connected(_))
    ));
    assert_eq!(
        *s.steps.asked.lock().unwrap(),
        ["server_info", "recover", "recover"]
    );
    assert!(nothing_pending(&s.backend));
    assert!(kept(&s).is_empty(), "the old password is gone");
    let saved = s.backend.saved_servers();
    assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
    assert_eq!(saved[0].username, "me");
}

/// A registration that waits for approval, or is refused, keeps nothing.
#[gpui::test]
fn a_registration_without_a_session_keeps_nothing(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(vec![], vec![]));
    s.steps
        .account
        .lock()
        .unwrap()
        .extend([Account::Ok, Account::Refused]);
    let form = || RegisterForm {
        address: "chat.example".to_owned(),
        username: "me".to_owned(),
        password: SecretString::from("password"),
        invite: None,
        keep: KeepChoice {
            remember: true,
            auto_login: true,
        },
    };
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.register(form(), cx)),
        Ok(BackendStep::PendingApproval)
    );
    assert!(nothing_pending(&s.backend));
    assert!(s.backend.saved_servers().is_empty());
    let b = s.backend.clone();
    assert!(run(cx, |cx| b.register(form(), cx)).is_err());
    assert!(nothing_pending(&s.backend));
}

/// The account is made once: while an earlier sign-out still runs only the
/// session is tried again, never the registration.
#[gpui::test]
fn a_registration_is_not_sent_again_while_a_sign_out_runs(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![], vec![Connect::SignOutPending, Connect::Ok]),
    );
    s.steps.account.lock().unwrap().push_back(Account::SignedIn);
    let form = RegisterForm {
        address: "chat.example".to_owned(),
        username: "me".to_owned(),
        password: SecretString::from("password"),
        invite: None,
        keep: KeepChoice {
            remember: true,
            auto_login: true,
        },
    };
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.register(form, cx)),
        Ok(BackendStep::SigningOut)
    );
    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.retry_connect(cx)),
        Ok(BackendStep::Connected(_))
    ));
    assert_eq!(*s.steps.asked.lock().unwrap(), ["register"]);
    assert!(nothing_pending(&s.backend));
    // The boxes of the form behind the dialog count for the new account.
    assert_eq!(kept(&s).len(), 1);
    assert!(s.backend.saved_servers()[0].auto_login);
}

/// Edge case: a recovery whose session does not start. The password saved
/// before it is gone all the same, so no launch sends it.
#[gpui::test]
fn a_recovery_without_a_session_forgets_the_old_password(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok, Connect::Fail]),
    );
    s.steps.account.lock().unwrap().push_back(Account::Ok);
    let b = s.backend.clone();
    assert!(run(cx, |cx| b.sign_in(remembering(true), cx)).is_ok());
    assert_eq!(kept(&s).len(), 1);
    let form = RecoverForm {
        address: "chat.example".to_owned(),
        username: "Me".to_owned(),
        secret: SecretString::from("secret"),
        new_password: SecretString::from("new password"),
        keep: KeepChoice::default(),
    };
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.recover(form, cx)),
        Ok(BackendStep::NotConnected(FailureKind::Session))
    );
    assert!(kept(&s).is_empty());
    let saved = s.backend.saved_servers();
    assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
}

/// A sign-in that waits to connect ends its session when the wait is
/// given up, and one that cannot connect does so by itself.
#[gpui::test]
fn a_sign_in_that_does_not_connect_ends_its_session(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(
            vec![Password::SignedIn, Password::SignedIn],
            vec![Connect::SignOutPending, Connect::Fail],
        ),
    );
    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.sign_in(request(), cx)),
        Ok(BackendStep::SigningOut)
    ));
    cx.update(|cx| s.backend.abandon(cx));
    wait_for(cx, |_| *s.steps.ended.lock().unwrap() == 1);
    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.sign_in(request(), cx)),
        Ok(BackendStep::NotConnected(_))
    ));
    assert_eq!(*s.steps.ended.lock().unwrap(), 2);
    assert!(nothing_pending(&s.backend));
}

/// A sign-in that waits to connect when its screen goes ends its session.
#[gpui::test]
fn a_waiting_sign_in_that_is_let_go_ends_its_session(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::SignedIn], vec![Connect::SignOutPending]),
    );
    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.sign_in(request(), cx)),
        Ok(BackendStep::SigningOut)
    ));
    cx.update(|cx| (s.backend.letting_go())(cx));
    wait_for(cx, |_| *s.steps.ended.lock().unwrap() == 1);
    let b = s.backend.clone();
    assert!(run(cx, |cx| b.retry_connect(cx)).is_err());
}

/// Starts a sign-in, cancels it while `step` runs and lets the step go
/// on: whether the cancel was in time, and the answer.
fn cancelled_during(cx: &mut TestAppContext, s: &Setup, step: &'static str) -> (bool, StepResult) {
    let release = s.steps.hold(step);
    let b = s.backend.clone();
    let task = cx.update(|cx| b.sign_in(remembering(true), cx));
    wait_for(cx, |_| s.steps.held.lock().unwrap().is_empty());
    let in_time = cx.update(|cx| s.backend.cancel(cx));
    drop(release);
    (in_time, run(cx, |_| task))
}

/// A sign-in cancelled on its way signs nobody in: the session the
/// server made ends, and nothing of it is saved. Once its session starts
/// it goes on as if nothing was asked.
#[gpui::test]
fn a_cancelled_sign_in_leaves_nothing_behind(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(
            vec![
                Password::SignedIn,
                Password::SignedIn,
                Password::Totp,
                Password::SignedIn,
                Password::SignedIn,
            ],
            vec![Connect::SignOutPending, Connect::Ok],
        ),
    );
    let gone = (true, Err(FailureKind::Session.into()));
    assert_eq!(cancelled_during(cx, &s, "password"), gone);
    assert_eq!(*s.steps.ended.lock().unwrap(), 1);
    assert_eq!(cancelled_during(cx, &s, "ready"), gone);
    assert_eq!(*s.steps.ended.lock().unwrap(), 2);
    assert!(s.steps.remembered.lock().unwrap().is_empty());

    // A question that waits goes too, and the next sign-in is its own.
    assert_eq!(cancelled_during(cx, &s, "password"), gone);
    assert!(nothing_pending(&s.backend));
    assert!(s.backend.saved_servers().is_empty());
    assert!(s.steps.kept.lock().unwrap().is_empty());

    // Too late while it connects; in time again while it waits for a
    // sign-out.
    let (in_time, answer) = cancelled_during(cx, &s, "connect");
    assert!(!in_time);
    assert_eq!(answer, Ok(BackendStep::SigningOut));
    assert!(cx.update(|cx| s.backend.cancel(cx)));
    wait_for(cx, |_| *s.steps.ended.lock().unwrap() == 3);
    assert!(s.backend.saved_servers().is_empty());

    let (in_time, answer) = cancelled_during(cx, &s, "connect");
    assert!(!in_time);
    assert!(matches!(answer, Ok(BackendStep::Connected(_))));
    assert_eq!(s.backend.saved_servers().len(), 1);
    assert_eq!(s.steps.kept.lock().unwrap().len(), 1);
}

/// UI-46: coming back to a server uses the kept session and changes
/// nothing that was remembered. Once that session is over, only a
/// remembered password is sent; without one the user is asked.
#[gpui::test]
fn coming_back_keeps_the_sign_in_choices(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(
            vec![Password::SignedIn, Password::SignedIn],
            vec![Connect::Ok; 3],
        ),
    );
    let key = s.backend.profiles.add("", "chat.example").unwrap();
    let back = |cx: &mut TestAppContext| {
        let (b, key) = (s.backend.clone(), key.clone());
        run(cx, |cx| b.come_back(&key, UserId::new(7), cx))
    };
    let b = s.backend.clone();
    assert!(run(cx, |cx| b.sign_in(remembering(true), cx)).is_ok());
    s.steps.sessions.lock().unwrap().push_back(Session::Live);
    for typed in [1, 2] {
        let step = back(cx);
        assert!(matches!(step, Ok(BackendStep::Connected(_))), "{step:?}");
        assert_eq!(s.steps.typed.lock().unwrap().len(), typed);
        let saved = &s.backend.saved_servers()[0];
        assert_eq!((saved.remembered, saved.auto_login), (UserId::new(7), true));
        assert_eq!(kept(&s), [((key.clone(), 7), "password".to_owned())]);
    }

    s.backend.profiles.set_login(&key, None, false).unwrap();
    assert_eq!(back(cx), Err(FailureKind::SignInAgain.into()));
    assert_eq!(s.steps.typed.lock().unwrap().len(), 2, "nothing sent");
    assert!(nothing_pending(&s.backend));
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.come_back("gone:443", UserId::new(7), cx)),
        Err(FailureKind::SignInAgain.into())
    );
}
