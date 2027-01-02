//! The certificate prompt: what is shown, trusted and pinned.

use feat_connect::PhoneStep;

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

/// A certificate as the system names it, and as a code does.
const SHOWN: &str = "0A:0A:0A:0A:0A:0A:0A:0A:0A:0A:0A:0A:0A:0A:0A:0A:\
                     0A:0A:0A:0A:0A:0A:0A:0A:0A:0A:0A:0A:0A:0A:0A:0A";

fn code(cert: &str) -> ScannedCode {
    ScannedCode::for_test("chat.example", "0123456789abcdef", Some(&cert.repeat(32)))
}

/// A scanned code never goes to a server with another certificate than the
/// one it names, and the next sign-in there does not offer that one either.
#[gpui::test]
fn a_scanned_code_goes_only_to_the_server_it_names(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(vec![Password::Cert(SHOWN), Password::Cert(SHOWN)], vec![]),
    );
    let other = Err(FailureKind::OtherCertificate.into());
    let scan = |cert: &str, cx: &mut TestAppContext| {
        let seen = Account::Cert(SHOWN);
        s.steps.account.lock().unwrap().push_back(seen);
        let (b, code) = (s.backend.clone(), code(cert));
        run(cx, |cx| b.scanned_code(code, cx))
    };
    let sign_in = |cx: &mut TestAppContext| {
        let b = s.backend.clone();
        run(cx, |cx| b.sign_in(request(), cx))
    };
    assert_eq!(scan("bb", cx), other);
    assert!(nothing_pending(&s.backend));
    assert_eq!(sign_in(cx), other);
    assert_eq!(*s.steps.asked.lock().unwrap(), ["server_info"]);

    // A new code of that server counts from now on. Its certificate is
    // asked about like any other.
    assert!(matches!(scan("0a", cx), Ok(BackendStep::Certificate(_))));
    assert!(s.steps.trusted.lock().unwrap().is_empty());
    let asked = sign_in(cx);
    assert!(
        matches!(asked, Ok(BackendStep::Certificate(_))),
        "{asked:?}"
    );
    assert!(!s.steps.asked.lock().unwrap().contains(&"claim"));
}

/// Once its certificate is trusted, the scan goes on by itself.
#[gpui::test]
fn a_scan_goes_on_after_the_certificate_is_trusted(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(vec![], vec![]));
    let answers = [Account::Cert(SHOWN), Account::Ok];
    s.steps.account.lock().unwrap().extend(answers);
    s.steps.claims.lock().unwrap().push_back("47");
    let b = s.backend.clone();
    let Ok(BackendStep::Certificate(prompt)) = run(cx, |cx| b.scanned_code(code("0a"), cx)) else {
        panic!("a certificate prompt");
    };
    let b = s.backend.clone();
    let step = run(cx, |cx| b.trust_certificate(prompt.fingerprint, cx));
    let Ok(BackendStep::Phone(PhoneStep::Confirm { number, host })) = step else {
        panic!("the question whose account it is");
    };
    assert_eq!(
        (number.number.as_str(), host.as_str()),
        ("47", "chat.example")
    );
    let asked = ["server_info", "server_info", "claim"];
    assert_eq!(*s.steps.asked.lock().unwrap(), asked);
}

#[derive(Default)]
struct TakenBack(std::sync::Mutex<Vec<Arc<str>>>);

impl owncord_client::platform::Notifier for TakenBack {
    fn show(&self, _: owncord_client::platform::Notice) {}
    fn withdraw(&self, _: &owncord_client::platform::NoticeTag) {}
    fn withdraw_server(&self, server: &Arc<str>) {
        self.0.lock().unwrap().push(Arc::clone(server));
    }
}

/// Edge case: nobody signed in to it in this run.
#[gpui::test]
fn a_removed_server_takes_its_notices_along(cx: &mut TestAppContext) {
    let s = setup(cx, FakeSteps::new(vec![], vec![]));
    let taken = Arc::new(TakenBack::default());
    let notifier = Arc::clone(&taken);
    cx.update(|cx| crate::alerts::install(notifier, cx));
    let key = s.backend.profiles.add("", "chat.example").unwrap();
    cx.update(|cx| s.backend.forget_server("other.example", cx));
    assert!(taken.0.lock().unwrap().is_empty(), "not in the list");
    cx.update(|cx| s.backend.forget_server(&key, cx));
    assert_eq!(*taken.0.lock().unwrap(), [Arc::from(key)]);
}

/// What the user chose for a server goes with it, and nothing else does.
#[gpui::test]
fn a_removed_server_takes_its_choices_along(cx: &mut TestAppContext) {
    use owncord_client::notify::Level;
    use owncord_client::types::ChannelId;

    let s = setup(cx, FakeSteps::new(vec![], vec![]));
    let volumes = Arc::new(owncord_client::PeerVolumeStore::default());
    s.backend.client.set_peer_volumes(Arc::clone(&volumes));
    let models = cx.update(|cx| {
        cx.new(|cx| {
            owncord_viewmodel::ViewModels::new(
                cx,
                owncord_viewmodel::TimeZone::UTC,
                Rc::new(|_| {}),
            )
        })
    });
    cx.update(|cx| crate::follow::server_choices::follow(&models, cx));
    let (levels, layout) = models.read_with(cx, |m, _| (m.notify_levels.clone(), m.layout.clone()));
    let key = s.backend.profiles.add("", "chat.example").unwrap();
    let (channel, user) = (ChannelId::new(3).unwrap(), UserId::new(7).unwrap());
    let quiet = owncord_client::PeerSound {
        muted: true,
        ..owncord_client::PeerSound::DEFAULT
    };
    for server in [key.as_str(), "other.example"] {
        levels.update(cx, |l, cx| {
            l.set_server_level(server, Some(Level::All), cx);
            l.mute(server, channel, None, cx);
        });
        layout.update(cx, |l, _| l.close_welcome(server, "Welcome!"));
        volumes.server(server).set(user, quiet);
    }
    let kept = |server: &str, cx: &mut TestAppContext| {
        let level = levels.read_with(cx, |l, _| {
            l.choices().server_level(server).is_some() || !l.mutes(server).is_empty()
        });
        let closed = layout.read_with(cx, |l, _| l.welcome_closed(server, "Welcome!"));
        [level, closed, !volumes.server(server).all().is_empty()]
    };
    cx.update(|cx| s.backend.forget_server(&key, cx));
    assert_eq!(kept(&key, cx), [false; 3]);
    assert_eq!(kept("other.example", cx), [true; 3]);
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
