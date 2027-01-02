//! When the question about a server's certificate opens, and what answers it.

use super::*;

/// The certificate of a typed address is asked about once, before anything is
/// sent, and never over somebody's typing: it waits until the form's fields
/// are left. Trusting it goes on in the form (D-484).
#[gpui::test]
fn a_certificate_is_asked_about_once_the_typing_is_over(cx: &mut TestAppContext) {
    let fake = untrusted("h");
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|window, _| window.activate_window());
    vcx.simulate_input("h");
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(*fake.certificates_asked.borrow(), ["h"]);
    vcx.simulate_input("u");
    vcx.simulate_keystrokes("tab");
    vcx.executor().advance_clock(Duration::from_secs(5));
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form, "still in the fields");
    let values = vcx.read_entity(&view, |v, cx| v.form_values(cx));
    assert_eq!(values, ("h".into(), "u".into()), "no key was lost");

    // The eye of the password field, on the way to the tick boxes.
    vcx.simulate_keystrokes("tab");
    vcx.executor().advance_clock(Duration::from_millis(500));
    vcx.run_until_parked();
    assert!(matches!(stage(&view, &mut vcx), Stage::Certificate(_)));
    vcx.update(|w, cx| view.update(cx, |v, cx| v.trust_certificate(w, cx)));
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    assert_eq!(*fake.calls.borrow(), ["trust offered AA:BB"]);

    // The field left to fill in has the keyboard, and the address did not
    // change: no second question.
    vcx.simulate_keystrokes("shift-tab shift-tab tab tab");
    vcx.simulate_input("p");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(*fake.certificates_asked.borrow(), ["h"]);
    let last = fake.calls.borrow().last().cloned();
    assert_eq!(last.as_deref(), Some("sign_in h u p"));
}

/// Edge case: Tab passes over the form's other controls and is back in a
/// field at once. The question stays away.
#[gpui::test]
fn a_question_waits_for_a_field_that_is_left_only_for_a_moment(cx: &mut TestAppContext) {
    let fake = untrusted("h");
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|window, _| window.activate_window());
    vcx.simulate_input("h");
    vcx.simulate_keystrokes("tab tab tab");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("shift-tab");
    vcx.executor().advance_clock(Duration::from_secs(5));
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    vcx.simulate_keystrokes("tab");
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    assert!(matches!(stage(&view, &mut vcx), Stage::Certificate(_)));
}

/// Edge case: the question opens while a key is on its way that was meant for
/// the form. Tab and Enter right after it do not trust the certificate; a
/// moment later they do.
#[gpui::test]
fn a_key_meant_for_the_form_trusts_nothing(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let prompt = CertPrompt {
        host: "chat.example:8443".into(),
        fingerprint: "AA:BB".into(),
        previous: None,
    };
    let replies = [Ok(BackendStep::Certificate(prompt)), Ok(connected())];
    fake.replies.borrow_mut().extend(replies);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    sign_in_by_keyboard(&mut vcx);
    vcx.simulate_keystrokes("tab");
    testing::press(&mut vcx, "enter");
    vcx.run_until_parked();
    assert!(matches!(stage(&view, &mut vcx), Stage::Certificate(_)));
    vcx.executor().advance_clock(owncord_ui::dialog::SETTLE);
    testing::press(&mut vcx, "enter");
    vcx.run_until_parked();
    let last = fake.calls.borrow().last().cloned();
    assert_eq!(last.as_deref(), Some("trust AA:BB"));
}
