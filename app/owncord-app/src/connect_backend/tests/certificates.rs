//! The certificate prompt: what is shown, trusted and pinned.

use super::*;

/// The password stays pending only while a certificate prompt waits to
/// resume the step.
#[gpui::test]
fn the_password_is_kept_only_for_a_certificate_prompt(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::Fail, Password::Cert("AA")], vec![]),
    );
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.sign_in(request(), cx)),
        Err(FailureKind::Session.into())
    );
    assert!(
        !s.backend.sign_ins.newest_attempt().step_pending(),
        "cleared on failure"
    );
    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.sign_in(request(), cx)),
        Ok(BackendStep::Certificate(_))
    ));
    assert!(
        s.backend.sign_ins.newest_attempt().step_pending(),
        "kept to resume"
    );
}

/// The question before a password pins what it showed and nothing else,
/// and leaves the attempts alone.
#[gpui::test]
fn a_certificate_is_asked_about_before_a_sign_in(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(vec![], vec![]));
    let ask = |cx: &mut TestAppContext| {
        let found = Rc::new(RefCell::new(None));
        let (b, f) = (s.backend.clone(), Rc::clone(&found));
        cx.update(|cx| {
            let task = b.certificate("chat.example", cx);
            cx.spawn(async move |_| *f.borrow_mut() = Some(task.await))
                .detach();
        });
        wait_for(cx, |_| found.borrow().is_some());
        found.take().unwrap()
    };
    s.steps.account.lock().unwrap().push_back(Account::Ok);
    assert_eq!(ask(cx), None, "trusted");
    let shown = |host: &str, fingerprint: &str| CertPrompt {
        host: host.to_owned().into(),
        fingerprint: fingerprint.to_owned().into(),
        previous: None,
    };
    let mut last = shown("", "");
    for (other, trusted) in [("BB", false), ("host", false), ("", true)] {
        s.steps
            .account
            .lock()
            .unwrap()
            .push_back(Account::Cert("AA"));
        let prompt = ask(cx).expect("a prompt");
        assert_eq!(prompt.fingerprint.as_ref(), "AA");
        let given = match other {
            "BB" => shown(&prompt.host, "BB"),
            "host" => shown("other.example", "AA"),
            _ => prompt.clone(),
        };
        last = prompt;
        let b = s.backend.clone();
        let step = run(cx, |cx| b.trust_offered(&given, cx));
        assert_eq!(step == Ok(BackendStep::Trusted), trusted);
    }
    assert_eq!(*s.steps.trusted.lock().unwrap(), ["AA"]);
    let b = s.backend.clone();
    let again = run(cx, |cx| b.trust_offered(&last, cx));
    assert_eq!(again, Err(FailureKind::Certificate.into()), "once");
    assert!(nothing_pending(&s.backend));
    assert!(s.steps.typed.lock().unwrap().is_empty());
}

/// Trust pins only the certificate the prompt showed; a different
/// fingerprint pins nothing and drops the pending sign-in.
#[gpui::test]
fn only_the_certificate_shown_is_trusted(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(
            vec![
                Password::Cert("AA"),
                Password::Cert("AA"),
                Password::SignedIn,
            ],
            vec![Connect::Ok],
        ),
    );
    let b = s.backend.clone();
    let Ok(BackendStep::Certificate(prompt)) = run(cx, |cx| b.sign_in(request(), cx)) else {
        panic!("a certificate prompt");
    };
    assert_eq!(prompt.fingerprint.as_ref(), "AA");
    let b = s.backend.clone();
    assert_eq!(
        run(cx, |cx| b.trust_certificate("BB".into(), cx)),
        Err(FailureKind::Certificate.into())
    );
    assert!(s.steps.trusted.lock().unwrap().is_empty());
    assert!(nothing_pending(&s.backend));

    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.sign_in(request(), cx)),
        Ok(BackendStep::Certificate(_))
    ));
    let b = s.backend.clone();
    assert!(matches!(
        run(cx, |cx| b.trust_certificate("AA".into(), cx)),
        Ok(BackendStep::Connected(_))
    ));
    assert_eq!(*s.steps.trusted.lock().unwrap(), ["AA"]);
    assert!(nothing_pending(&s.backend));
}

/// A certificate accepted while signed in is pinned as it was shown; a
/// session that is gone by then is left alone.
#[gpui::test]
fn a_certificate_accepted_while_signed_in_is_pinned(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(vec![], vec![]));
    let pending = owncord_testserver::pending_cert("chat.example:443", "BB", Some("AA"));
    let session = SessionId::new(1).unwrap();
    cx.update(|cx| s.backend.trust_for_session(session, pending, cx));
    // It runs on real runtime threads, outside the test clock.
    let end = Instant::now() + Duration::from_secs(10);
    while s.steps.trusted.lock().unwrap().is_empty() && Instant::now() < end {
        std::thread::yield_now();
    }
    assert_eq!(*s.steps.trusted.lock().unwrap(), ["BB"]);
}
