//! The sign-in at launch, and taking over from it.

use super::*;

/// A saved server that signs in at launch.
fn to_launch(s: &Setup) -> String {
    let profiles = &s.backend.profiles;
    let key = profiles.add("", "chat.example").unwrap();
    let user = UserId::new(7);
    profiles
        .remember(&key, "chat.example", "me", user, 5)
        .unwrap();
    profiles.set_login(&key, user, true).unwrap();
    key
}

/// Runs `other` while the launch of the server waits in `step`; the
/// answers of the launch and of `other`.
fn during_launch(
    cx: &mut TestAppContext,
    s: &Setup,
    step: &'static str,
    other: impl FnOnce(&ClientConnect, &str, &mut App) -> StepTask,
) -> (Option<StepResult>, StepResult) {
    let key = to_launch(s);
    let release = s.steps.hold(step);
    let done = Rc::new(RefCell::new(None));
    let d = Rc::clone(&done);
    cx.update(|cx| {
        let launch = s.backend.launch(&key, cx);
        cx.spawn(async move |_| *d.borrow_mut() = Some(launch.await))
            .detach();
    });
    wait_for(cx, |_| s.steps.held.lock().unwrap().is_empty());
    let task = cx.update(|cx| other(&s.backend, &key, cx));
    // Once its session starts, `other` waits for the launch.
    let mut release = Some(release);
    if step == "connect" {
        release.take();
    }
    let answer = run(cx, |_| task);
    drop(release);
    wait_for(cx, |_| done.borrow().is_some());
    let launched = done.borrow_mut().take().unwrap();
    (launched, answer)
}

/// A server that gives no answer at launch gets its session with the
/// token kept, which waits for it; nothing says it connected. Without a
/// token there is nothing to wait with.
#[gpui::test]
fn a_launch_does_not_wait_for_a_server_that_is_away(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(vec![], vec![Connect::Ok]));
    let key = to_launch(&s);
    let launch = |cx: &mut TestAppContext, s: &Setup| {
        let backend = s.backend.clone();
        let key = key.clone();
        run(cx, |cx| {
            let launch = backend.launch(&key, cx);
            cx.background_executor()
                .spawn(async move { launch.await.unwrap() })
        })
    };
    s.steps
        .sessions
        .lock()
        .unwrap()
        .extend([Session::Unreachable, Session::Unreachable]);
    assert_eq!(
        launch(cx, &s),
        Err(FailureKind::Unreachable(Unreached::Down).into())
    );

    *s.steps.has_token.lock().unwrap() = true;
    let Ok(BackendStep::Connected(info)) = launch(cx, &s) else {
        panic!("the session starts");
    };
    assert!(info.waiting);
    assert_eq!(s.backend.saved_servers()[0].last_connected, Some(5));
    assert!(s.steps.typed.lock().unwrap().is_empty());
}

/// A server that is there but says nothing is not waited for either.
#[gpui::test]
fn a_launch_gives_a_silent_server_a_few_seconds(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(vec![], vec![Connect::Ok]));
    let key = to_launch(&s);
    *s.steps.has_token.lock().unwrap() = true;
    let _silent = s.steps.hold("session");
    let backend = s.backend.clone();
    let answer = run(cx, |cx| {
        let launch = backend.launch(&key, cx);
        cx.background_executor()
            .spawn(async move { launch.await.unwrap() })
    });
    assert!(matches!(answer, Ok(BackendStep::Connected(i)) if i.waiting));
}

/// The user signs in to a server the launch still works on: theirs goes
/// on and the other leaves nothing behind.
#[gpui::test]
fn the_user_takes_over_from_a_launch(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
    );
    s.steps.sessions.lock().unwrap().push_back(Session::Live);
    let (launched, answer) = during_launch(cx, &s, "session", |b, _, cx| b.sign_in(request(), cx));
    assert_eq!(launched, None);
    assert!(matches!(answer, Ok(BackendStep::Connected(_))));
    assert_eq!(*s.steps.typed.lock().unwrap(), ["password"]);
}

/// Too late to take over: the session of the launch is the one there is.
#[gpui::test]
fn a_session_of_the_launch_that_starts_already_stays(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
    );
    s.steps.sessions.lock().unwrap().push_back(Session::Live);
    let (launched, answer) =
        during_launch(cx, &s, "connect", |b, key, cx| b.come_back(key, None, cx));
    assert!(matches!(launched, Some(Ok(BackendStep::Connected(_)))));
    let key = SharedString::from("chat.example");
    assert_eq!(answer, Ok(BackendStep::OpenAlready(key)));
    assert!(s.steps.typed.lock().unwrap().is_empty());
}

/// A server removed while the launch signs in to it does not come back.
#[gpui::test]
fn a_server_removed_during_the_launch_stays_away(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(vec![], vec![Connect::Ok]));
    s.steps.sessions.lock().unwrap().push_back(Session::Live);
    let (launched, _) = during_launch(cx, &s, "session", |b, key, cx| {
        b.forget_server(key, cx);
        gpui::Task::ready(Err(FailureKind::Session.into()))
    });
    assert_eq!(launched, None);
    assert!(s.backend.saved_servers().is_empty());

    // Also when its session starts already.
    let s = setup(cx, FakeSteps::new(vec![], vec![Connect::Ok]));
    s.steps.sessions.lock().unwrap().push_back(Session::Live);
    let _ = during_launch(cx, &s, "connect", |b, key, cx| {
        b.forget_server(key, cx);
        gpui::Task::ready(Err(FailureKind::Session.into()))
    });
    wait_for(cx, |_| s.backend.client.live_sign_ins() == 0);
    assert!(s.backend.saved_servers().is_empty());
}

/// A server the user signs in to while the launch waits for its next try
/// is theirs: the launch does not come after it.
#[gpui::test]
fn a_launch_leaves_a_server_that_was_taken_over(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(vec![Password::Totp], vec![]));
    let key = to_launch(&s);
    let b = s.backend.clone();
    let step = run(cx, |cx| b.sign_in(request(), cx));
    assert_eq!(step, Ok(BackendStep::NeedsTotp));
    let done = Rc::new(RefCell::new(None));
    let d = Rc::clone(&done);
    cx.update(|cx| {
        let launch = b.launch(&key, cx);
        cx.spawn(async move |_| *d.borrow_mut() = Some(launch.await))
            .detach();
    });
    wait_for(cx, |_| done.borrow().is_some());
    assert_eq!(done.take(), Some(None));
    assert_eq!(s.steps.typed.lock().unwrap().len(), 1);
}

/// The saved password belongs to the saved username: another username
/// gets nothing from the keychain.
#[gpui::test]
fn a_saved_password_is_only_for_its_username(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
    );
    s.backend.profiles.add("", "chat.example").unwrap();
    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.sign_in(remembering(false), cx)),
        Ok(BackendStep::Connected(_))
    ));
    let other = SignInRequest {
        username: "someone".to_owned(),
        ..saved_request()
    };
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.sign_in(other, cx)),
        Err(FailureKind::SavedPasswordGone.into())
    );
    assert!(s.steps.typed.lock().unwrap().len() == 1, "nothing was sent");
    assert_eq!(kept(&s).len(), 1, "and nothing was forgotten");
}
