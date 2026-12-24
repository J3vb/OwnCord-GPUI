//! Several servers: one whose session ended, one that needs the user, and
//! what was asked for meanwhile.

use super::*;

/// A session that ended for good leaves only its tab: another account signs
/// in to the server, which closes it, and an invite there opens the form.
#[gpui::test]
fn an_ended_session_keeps_nobody_out(cx: &mut TestAppContext) {
    use owncord_client::types::{ConnectionState, TerminalReason};
    let fake = Rc::new(Fake::default());
    let key = owncord_client::platform::server_key_of("h").unwrap();
    let key = key.as_str();
    fake.servers.borrow_mut().push(SavedServer {
        address: "h".into(),
        ..saved(key, "Home", "alice")
    });
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|_, cx| {
        models.read(cx).servers.clone().update(cx, |s, _| {
            s.signed_in(key, "Home", session());
            let ended = ConnectionState::Terminal(TerminalReason::SessionReplaced);
            s.set_state(session(), &ended);
        });
        let link = "owncord://invite/abc123?host=h";
        let link = owncord_client::platform::deep_link::invite_input(link).unwrap();
        ViewModels::open_invite(&models, link, cx);
    });
    vcx.run_until_parked();
    let main = vcx.read_entity(&models, |m, cx| m.navigator.read(cx).main());
    assert_eq!(main, Route::Connect);
    assert!(dialog_open(&view, &mut vcx), "the register form");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();

    vcx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.fill_form_for_test(["h", "u", "p"], w, cx);
            v.submit(w, cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(
        calls(&fake),
        [format!("close {}", session().get()), "sign_in h u p".into()]
    );
}

/// What the screen was asked for while a certificate waited for its answer
/// comes up once that is refused.
#[gpui::test]
fn a_refused_certificate_leads_on_to_what_was_asked_for(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let prompt = CertPrompt {
        host: "h:8443".into(),
        fingerprint: "AA:BB".into(),
        previous: None,
    };
    (fake.replies.borrow_mut()).push_back(Ok(BackendStep::Certificate(prompt)));
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    sign_in_by_keyboard(&mut vcx);
    go_to(
        &models,
        &mut vcx,
        invite("owncord://invite/abc123?host=chat.example"),
    );
    assert!(matches!(stage(&view, &mut vcx), Stage::Certificate(_)));
    assert!(!dialog_open(&view, &mut vcx));
    vcx.update(|w, cx| view.update(cx, |v, cx| v.reject_certificate(w, cx)));
    vcx.run_until_parked();
    assert!(dialog_open(&view, &mut vcx), "the invite");
}

/// A server that needs the user says so while another one is on screen. The
/// message stays when the user looks at other servers, and goes once they are
/// signed in there.
#[gpui::test]
fn a_launch_says_who_needs_the_user_until_they_are_in(cx: &mut TestAppContext) {
    let fake = launching(
        &["home", "work", "club"],
        [
            ("home", 0, signed_in_to("home", 1)),
            ("work", 1, Some(Ok(BackendStep::NeedsTotp))),
            ("club", 2, Some(Ok(BackendStep::NeedsTotp))),
        ],
    );
    let (_view, models, mut vcx) = open(cx, Rc::clone(&fake));
    wait(&mut vcx, 1);
    wait(&mut vcx, 1);
    let said = |vcx: &mut VisualTestContext| -> Vec<String> {
        let shown = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
        shown.into_iter().map(|t| t.message).collect()
    };
    let (work, club) = (
        "work needs you to sign in again.".to_owned(),
        "club needs you to sign in again.".to_owned(),
    );
    assert_eq!(said(&mut vcx), [work.clone(), club.clone()]);
    vcx.update(|_, cx| owncord_ui::toast::clear(cx));
    assert_eq!(said(&mut vcx), [work, club.clone()]);
    let servers = vcx.read_entity(&models, |m, _| m.servers.clone());
    servers.update(&mut vcx, |s, cx| {
        s.signed_in("work", "work", SessionId::new(2).unwrap());
        cx.notify();
    });
    vcx.run_until_parked();
    assert_eq!(said(&mut vcx), [club]);
}
