//! Kept sessions: what outlives a run and what a later one uses.

use super::*;

/// A server saved by a sign-in remembers the account, and removing it
/// clears that account's keychain entries.
#[gpui::test]
fn the_token_outlives_the_run_only_with_remember(cx: &mut TestAppContext) {
    let passwords = vec![Password::SignedIn, Password::SignedIn];
    let s = setup(
        cx,
        FakeSteps::new(passwords, vec![Connect::Ok, Connect::Ok]),
    );
    let b = s.backend.clone();
    assert!(run(cx, |cx| b.sign_in(request(), cx)).is_ok());
    let b = s.backend.clone();
    assert!(run(cx, |cx| b.sign_in(remembering(false), cx)).is_ok());
    assert_eq!(*s.steps.remembered.lock().unwrap(), [false, true]);
}

/// Edge case: the list of servers cannot be saved (a newer version wrote
/// its file). Nothing could remove a remembered sign-in later, so it
/// lasts for this run, and the user hears that.
#[gpui::test]
fn without_a_saved_list_the_sign_in_lasts_this_run(cx: &mut TestAppContext) {
    let steps = FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]);
    let s = setup_with(cx, steps, ProfileStore::new(None));
    let b = s.backend.clone();
    let Ok(BackendStep::Connected(info)) = run(cx, |cx| b.sign_in(remembering(true), cx)) else {
        panic!("not connected");
    };
    assert!(
        info.notes
            .contains(&feat_connect::SignInNote::PasswordNotSaved)
    );
    assert_eq!(*s.steps.remembered.lock().unwrap(), [false]);
    assert!(kept(&s).is_empty());
    assert_eq!(s.backend.saved_servers()[0].remembered, None);
}

#[gpui::test]
fn a_log_out_left_over_is_removed_at_the_next_start(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(Vec::new(), Vec::new()));
    let user = UserId::new(7).unwrap();
    let key = s.backend.profiles.add("Chat", "chat.example").unwrap();
    s.backend.profiles.leave(&key, user, Parts::SIGN_IN);
    let b = s.backend.clone();
    cx.update(|cx| b.retry_removals(cx));
    wait_for(cx, |_| s.backend.profiles.leftovers().is_empty());
    assert_eq!(*s.steps.removed.lock().unwrap(), [(key, 7)]);
}

/// Edge case: a second sign-in starts while the first is still running.
/// Each keeps its own pending state, and the next step goes on with the
/// newest.
#[gpui::test]
fn a_newer_attempt_does_not_share_state_with_the_older(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(Vec::new(), Vec::new()));
    let older = s.backend.sign_ins.new_attempt();
    older.set_saved_from(UserId::new(1));
    let newer = s.backend.sign_ins.new_attempt();
    newer.set_saved_from(UserId::new(2));
    assert_eq!(older.saved_from(), UserId::new(1));
    assert_eq!(
        s.backend.sign_ins.newest_attempt().saved_from(),
        UserId::new(2)
    );
    cx.update(|cx| s.backend.abandon(cx));
    assert_eq!(older.saved_from(), UserId::new(1));
}

#[gpui::test]
fn a_step_that_still_runs_keeps_its_state(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(Vec::new(), Vec::new()));
    let attempt = s.backend.sign_ins.new_attempt();
    attempt.set_saved_from(UserId::new(1));
    let running = s.backend.sign_ins.hold_step();
    cx.update(|cx| s.backend.abandon(cx));
    cx.update(|cx| (s.backend.letting_go())(cx));
    assert_eq!(attempt.saved_from(), UserId::new(1));
    drop(running);
    cx.update(|cx| s.backend.abandon(cx));
    assert_eq!(attempt.saved_from(), None);
}

/// While the server still accepts the kept session, a saved sign-in sends
/// no password: the remembered one stays, Auto connect follows the box,
/// and a cleared Remember box forgets it.
#[gpui::test]
fn a_kept_session_signs_in_without_the_password(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(
            vec![Password::SignedIn],
            vec![Connect::Ok, Connect::Ok, Connect::Ok],
        ),
    );
    let key = s.backend.profiles.add("", "chat.example").unwrap();
    let sign_in = |cx: &mut TestAppContext, request| {
        let b = s.backend.clone();
        let step = run(cx, |cx| b.sign_in(request, cx));
        assert!(matches!(step, Ok(BackendStep::Connected(_))), "{step:?}");
        assert!(nothing_pending(&s.backend));
    };
    sign_in(cx, remembering(false));
    s.steps
        .sessions
        .lock()
        .unwrap()
        .extend([Session::Live, Session::Live]);

    sign_in(
        cx,
        SignInRequest {
            auto_login: true,
            ..saved_request()
        },
    );
    assert_eq!(kept(&s), [((key, 7), "password".to_owned())]);
    let saved = s.backend.saved_servers();
    assert_eq!(
        (saved[0].remembered, saved[0].auto_login),
        (UserId::new(7), true)
    );

    sign_in(
        cx,
        SignInRequest {
            remember: false,
            ..saved_request()
        },
    );
    assert!(kept(&s).is_empty(), "a cleared box forgets the password");
    assert_eq!(s.backend.saved_servers()[0].remembered, None);
    assert_eq!(s.steps.typed.lock().unwrap().len(), 1, "typed once");
}

/// Without an answer about the kept session the password stays home: a
/// server that cannot be reached ends the attempt, a certificate prompt
/// and a busy server ask about the same session again. Only a session
/// the server ended falls back to the saved password.
#[gpui::test]
fn an_unanswered_kept_session_never_sends_the_password(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(
            vec![Password::SignedIn, Password::SignedIn],
            vec![Connect::Ok, Connect::Ok],
        ),
    );
    let key = s.backend.profiles.add("", "chat.example").unwrap();
    let b = s.backend.clone();
    assert!(run(cx, |cx| b.sign_in(remembering(false), cx)).is_ok());
    s.steps.sessions.lock().unwrap().extend([
        Session::Unreachable,
        Session::Cert("AA"),
        Session::Busy,
    ]);

    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.sign_in(saved_request(), cx)),
        Err(FailureKind::Unreachable(Unreached::Down).into())
    );
    assert!(nothing_pending(&s.backend));

    let b = s.backend.clone();
    let step = run(cx, |cx| b.sign_in(saved_request(), cx));
    assert!(matches!(step, Ok(BackendStep::Certificate(_))), "{step:?}");
    let b = s.backend.clone();
    let step = run(cx, |cx| b.trust_certificate("AA".into(), cx));
    assert_eq!(step, Ok(BackendStep::Busy(Some(Duration::from_secs(20)))));
    assert_eq!(s.steps.typed.lock().unwrap().len(), 1, "typed once");

    let b = s.backend.clone();
    let step = run(cx, |cx| b.retry_connect(cx));
    assert!(matches!(step, Ok(BackendStep::Connected(_))), "{step:?}");
    assert_eq!(
        s.steps.typed.lock().unwrap().len(),
        2,
        "the session had ended"
    );
    assert_eq!(kept(&s), [((key, 7), "password".to_owned())]);
}

/// Edge case: a kept session that meets its own running sign-out. The
/// retry asks about it again instead of connecting with it, and nothing
/// is remembered that the sign-out removed.
#[gpui::test]
fn a_kept_session_that_is_signing_out_is_not_used(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(
            vec![Password::SignedIn],
            vec![Connect::Ok, Connect::SignOutPending, Connect::Ok],
        ),
    );
    s.backend.profiles.add("", "chat.example").unwrap();
    let b = s.backend.clone();
    assert!(run(cx, |cx| b.sign_in(remembering(false), cx)).is_ok());
    s.steps.sessions.lock().unwrap().push_back(Session::Live);
    let b = s.backend.clone();
    let step = run(cx, |cx| b.sign_in(saved_request(), cx));
    assert_eq!(step, Ok(BackendStep::SigningOut));

    s.steps.kept.lock().unwrap().clear();
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.retry_connect(cx)),
        Err(FailureKind::SavedPasswordGone.into())
    );
    assert_eq!(s.steps.connect.lock().unwrap().len(), 1, "not connected");
    assert_eq!(s.steps.typed.lock().unwrap().len(), 1, "typed once");

    // The sign-out finished while the sign-in connected.
    s.steps.sessions.lock().unwrap().push_back(Session::Live);
    let key = s.backend.saved_servers()[0].key.clone();
    s.backend
        .profiles
        .set_login(&key, UserId::new(7), true)
        .unwrap();
    let b = s.backend.clone();
    let step = run(cx, |cx| b.sign_in(saved_request(), cx));
    assert!(matches!(step, Ok(BackendStep::Connected(_))), "{step:?}");
    let saved = s.backend.saved_servers();
    assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
}
