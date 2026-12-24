//! Auto connect without Remember password: the session is kept, the password
//! never is (D-537).

use super::*;

fn auto_connect() -> SignInRequest {
    SignInRequest {
        auto_login: true,
        ..request()
    }
}

fn launch(cx: &mut TestAppContext, b: &ClientConnect) -> StepResult {
    let [key] = b.launch_servers().try_into().expect("one server");
    run(cx, |cx| {
        let launch = b.launch(&key, cx);
        cx.background_executor()
            .spawn(async move { launch.await.expect("nobody took over") })
    })
}

/// After a restart the kept session signs in. The password remembered before
/// is gone, and a changed one is not kept either; a log out ends it all.
#[gpui::test]
fn auto_connect_alone_keeps_the_session_and_no_password(cx: &mut TestAppContext) {
    let steps = FakeSteps::new(
        vec![Password::SignedIn, Password::SignedIn],
        vec![Connect::Ok, Connect::Ok],
    );
    let s = setup(cx, steps);
    let b = s.backend.clone();
    assert!(run(cx, |cx| b.sign_in(remembering(true), cx)).is_ok());
    assert_eq!(kept(&s).len(), 1);
    let step = run(cx, |cx| b.sign_in(auto_connect(), cx));
    let Ok(BackendStep::Connected(info)) = step else {
        panic!("not connected");
    };
    assert!(info.notes.is_empty());
    assert_eq!(*s.steps.remembered.lock().unwrap(), [true, true]);
    assert!(s.steps.run_only.lock().unwrap().is_empty());
    let hooks = b.account_hooks(info.session).unwrap();
    finish(cx, &b, async move {
        hooks.password_changed(&SecretString::from("changed")).await;
    });
    assert!(kept(&s).is_empty(), "no password");

    let file = b.profiles.to_file();
    let steps = FakeSteps::new(vec![], vec![Connect::Ok]);
    steps.sessions.lock().unwrap().push_back(Session::Live);
    let again = setup_with(cx, steps, ProfileStore::from_file(file, None));
    let b = again.backend.clone();
    let Ok(BackendStep::Connected(info)) = launch(cx, &b) else {
        panic!("not connected");
    };
    assert!(again.steps.typed.lock().unwrap().is_empty());
    let saved = b.saved_servers().remove(0);
    assert!(saved.session_only && saved.auto_login && saved.remembered.is_some());
    cx.update(|cx| b.log_out(info.session, cx));
    let saved = b.saved_servers().remove(0);
    assert_eq!((saved.remembered, saved.auto_login), (None, false));
    cx.run_until_parked();
}

/// A changed password that could not be saved is asked for at the next
/// start, so the session lasts this run only.
#[gpui::test]
fn a_new_password_that_is_not_saved_leaves_no_session_behind(cx: &mut TestAppContext) {
    let steps = FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]);
    let s = setup(cx, steps);
    let b = s.backend.clone();
    let Ok(BackendStep::Connected(info)) = run(cx, |cx| b.sign_in(remembering(true), cx)) else {
        panic!("not connected");
    };
    let hooks = b.account_hooks(info.session).unwrap();
    *s.steps.locked.lock().unwrap() = true;
    finish(cx, &b, async move {
        hooks.password_changed(&SecretString::from("changed")).await;
    });
    let saved = b.saved_servers().remove(0);
    assert_eq!((saved.remembered, saved.auto_login), (None, false));
    assert!(kept(&s).is_empty());
    let left = b.profiles.left_of(&saved.key, UserId::new(7).unwrap());
    assert!(left.is_none(), "nothing is left to remove");
    let run_only = s.steps.run_only.lock().unwrap().clone();
    assert_eq!(run_only, [(saved.key, 7)]);
}

/// Edge case: the server ended the session meanwhile. The user signs in
/// again, and what they chose stays.
#[gpui::test]
fn an_ended_session_asks_for_the_password_again(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(vec![], vec![]));
    let key = s.backend.profiles.add("Chat", "chat.example").unwrap();
    let user = UserId::new(7).unwrap();
    let profiles = &s.backend.profiles;
    profiles
        .remember(&key, "chat.example", "me", Some(user), 0)
        .unwrap();
    profiles.set_session_login(&key, user).unwrap();
    let b = s.backend.clone();
    assert_eq!(launch(cx, &b), Err(FailureKind::SignInAgain.into()));
    assert!(s.steps.typed.lock().unwrap().is_empty());
    let saved = b.saved_servers().remove(0);
    assert_eq!((saved.username.as_str(), saved.auto_login), ("me", true));
}

/// The menu of a server: off, the session ends with this run; on, the one
/// that runs is kept. Without one there is nothing to keep.
#[gpui::test]
fn the_kept_session_follows_the_menu(cx: &mut TestAppContext) {
    let steps = FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]);
    let s = setup(cx, steps);
    let b = s.backend.clone();
    assert!(run(cx, |cx| b.sign_in(auto_connect(), cx)).is_ok());
    let key = b.saved_servers()[0].key.clone();
    let set = |cx: &mut TestAppContext, on| {
        let answer = Rc::new(RefCell::new(None));
        let a = Rc::clone(&answer);
        cx.update(|cx| {
            let set = b.set_auto_login(&key, on, cx);
            cx.spawn(async move |_| *a.borrow_mut() = Some(set.await))
                .detach();
        });
        wait_for(cx, |_| answer.borrow().is_some());
        let saved = b.saved_servers().remove(0);
        assert_eq!(answer.take(), Some(saved.auto_login));
        (saved.auto_login, s.steps.run_only.lock().unwrap().len())
    };
    assert_eq!(set(cx, false), (false, 1));
    assert_eq!(set(cx, true), (true, 0));
    assert!(b.saved_servers()[0].session_only);
    set(cx, false);
    s.steps.run_only.lock().unwrap().clear();
    assert_eq!(set(cx, true), (false, 0), "nothing to keep");
    assert!(kept(&s).is_empty());
}
