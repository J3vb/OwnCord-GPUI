//! The sign-in form: where the keyboard goes when something is missing, and
//! what happens to it while a sign-in runs.

use super::*;

/// The first field that is missing takes the keyboard.
#[gpui::test]
fn a_missing_field_takes_the_keyboard(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let (_view, _, mut vcx) = open(cx, Rc::clone(&fake));
    // Each Enter names the next field, and what is typed lands there.
    for text in ["", "h", "u", "p"] {
        vcx.simulate_input(text);
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
    }
    assert_eq!(calls(&fake), ["sign_in h u p"]);
}

/// The same in the register dialog, up to the invite only this server asks
/// for.
#[gpui::test]
fn a_missing_field_of_a_registration_takes_the_keyboard(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.registrations.set(takes(RegistrationMode::Invite));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|w, cx| view.update(cx, |v, cx| v.open_register(w, cx)));
    vcx.run_until_parked();
    for text in ["", "h", "alice", "long enough", "abc123"] {
        vcx.simulate_input(text);
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.run_until_parked();
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
    }
    let last = calls(&fake).last().cloned();
    assert_eq!(last.as_deref(), Some("register h alice long enough abc123"));
}

/// While a sign-in runs the form keeps what was sent, so its answer stands
/// above the address it is about.
#[gpui::test]
fn the_form_keeps_what_was_sent(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        sign_in_delay: Duration::from_secs(5),
        ..Fake::default()
    });
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    sign_in_by_keyboard(&mut vcx);
    assert_eq!(stage(&view, &mut vcx), Stage::SigningIn);
    let values = |vcx: &mut VisualTestContext| vcx.read_entity(&view, |v, cx| v.form_values(cx));
    let sent = values(&mut vcx);
    vcx.simulate_keystrokes("shift-tab");
    vcx.simulate_input("x");
    assert_eq!(values(&mut vcx), sent);

    vcx.executor().advance_clock(Duration::from_secs(5));
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    vcx.simulate_input("x");
    assert_ne!(values(&mut vcx), sent, "it can be changed again");
}

/// A click on another server while a sign-in runs goes on with that one, and
/// a late answer to the first changes nothing. Edge case: once the session
/// starts it is too late.
#[gpui::test]
fn another_server_takes_over_from_a_sign_in(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        sign_in_delay: Duration::from_secs(5),
        ..Fake::default()
    });
    let mut home = remembered("home:8443", "Home", "alice", false);
    home.address = "home".into();
    let mut work = saved("work:8443", "Work", "bob");
    work.address = "work".into();
    fake.servers.borrow_mut().extend([home, work]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    sign_in_by_keyboard(&mut vcx);
    assert_eq!(stage(&view, &mut vcx), Stage::SigningIn);

    fake.connecting.set(true);
    click(&mut vcx, "server-work:8443");
    assert_eq!(stage(&view, &mut vcx), Stage::SigningIn, "it opens soon");
    fake.connecting.set(false);
    click(&mut vcx, "server-work:8443");
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    let values = vcx.read_entity(&view, |v, cx| v.form_values(cx));
    assert_eq!(values, ("work".into(), "bob".into()));
    vcx.executor().advance_clock(Duration::from_secs(5));
    vcx.run_until_parked();
    assert_eq!(vcx.read_entity(&view, |v, _| v.flow().error()), None);
}
