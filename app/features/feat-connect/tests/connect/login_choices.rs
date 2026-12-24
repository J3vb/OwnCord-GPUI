//! The Remember password and Auto connect tick boxes.

use owncord_client::types::UserId;

use super::*;

fn boxes(view: &Entity<ConnectView>, vcx: &mut VisualTestContext) -> (bool, bool) {
    vcx.read_entity(view, |v, _| v.login_choices())
}

/// A new sign-in stays signed in without its password; neither box ticks or
/// clears the other.
#[gpui::test]
fn a_new_sign_in_keeps_the_session_and_no_password(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.replies.borrow_mut().push_back(Ok(connected()));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    assert_eq!(boxes(&view, &mut vcx), (false, true));
    let tick = |vcx: &mut VisualTestContext, name| {
        click(vcx, name);
        boxes(&view, vcx)
    };
    assert_eq!(tick(&mut vcx, "auto-connect"), (false, false));
    assert_eq!(tick(&mut vcx, "auto-connect"), (false, true));
    assert_eq!(tick(&mut vcx, "remember-password"), (true, true));
    assert_eq!(tick(&mut vcx, "remember-password"), (false, true));
    vcx.update(|w, cx| view.update(cx, |v, cx| v.fill_form_for_test(["h", "u", "p"], w, cx)));
    vcx.update(|w, cx| view.update(cx, |v, cx| v.submit(w, cx)));
    assert_eq!(*fake.choices.borrow(), [(false, false, true)]);
}

/// Edge case: a server from before has its own setting, which one typed by
/// its address keeps too; a new address after it starts afresh. A box the
/// user set stays.
#[gpui::test]
fn the_boxes_follow_the_server_until_they_are_set(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers.borrow_mut().extend([
        known("work", "Work", "bob"),
        SavedServer {
            session_only: true,
            ..remembered("home", "Home", "alice", true)
        },
        saved("new", "New", ""),
    ]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    let pick = |vcx: &mut VisualTestContext, key| {
        vcx.update(|w, cx| view.update(cx, |v, cx| v.pick_server(key, w, cx)));
        boxes(&view, vcx)
    };
    assert_eq!(pick(&mut vcx, "work"), (false, false));
    assert_eq!(pick(&mut vcx, "home"), (false, true));
    assert!(!vcx.read_entity(&view, |v, cx| v.uses_saved_password(cx)));
    assert_eq!(pick(&mut vcx, "new"), (false, true));

    let type_address = |vcx: &mut VisualTestContext, host| {
        vcx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.fill_form_for_test([host, "u", "p"], w, cx);
                v.address_left(w, cx);
            })
        });
        vcx.run_until_parked();
        boxes(&view, vcx)
    };
    assert_eq!(type_address(&mut vcx, "work"), (false, false));
    assert_eq!(type_address(&mut vcx, "other"), (false, true));
    vcx.update(|_, cx| view.update(cx, |v, cx| v.set_auto_login(false, cx)));
    assert_eq!(type_address(&mut vcx, "home"), (false, false));
}

/// What goes out is what the boxes showed: they change with the address
/// while it is typed, so also before Enter in that field.
#[gpui::test]
fn enter_in_the_address_field_sends_the_boxes_shown(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers.borrow_mut().extend([
        known("work", "Work", "bob"),
        remembered("home", "Home", "alice", false),
        saved("new", "New", ""),
    ]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    let typed = |vcx: &mut VisualTestContext, host| {
        vcx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.pick_server("new", w, cx);
                v.fill_form_for_test(["", "u", "p"], w, cx);
            })
        });
        vcx.simulate_keystrokes("shift-tab");
        vcx.simulate_input(host);
        boxes(&view, vcx)
    };
    assert_eq!(typed(&mut vcx, "other"), (false, true));
    assert_eq!(typed(&mut vcx, "home"), (true, false));
    assert_eq!(typed(&mut vcx, "work"), (false, false));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(fake.calls.borrow().as_slice(), ["sign_in work u p"]);
    assert_eq!(*fake.choices.borrow(), [(false, false, false)]);
}

/// The form that follows a dialog is about the server the dialog sent to,
/// and its boxes with it. What was set for another server is not for it.
#[gpui::test]
fn the_form_after_a_dialog_shows_what_it_sends(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.registrations.set(takes(RegistrationMode::Open));
    fake.servers.borrow_mut().extend([
        known("work", "Work", "bob"),
        remembered("home", "Home", "alice", true),
    ]);
    let lost = Err(FailureKind::Unconfirmed.into());
    fake.replies.borrow_mut().push_back(lost);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.pick_server("work", w, cx);
            v.set_auto_login(true, cx);
        })
    });
    register(&view, &mut vcx, ["home", "carol", "long enough", ""]);
    assert!(!dialog_open(&view, &mut vcx));
    let form = vcx.read_entity(&view, |v, cx| v.form_values(cx));
    assert_eq!((form.0.as_ref(), form.1.as_ref()), ("home", "carol"));
    assert_eq!(boxes(&view, &mut vcx), (true, true));

    vcx.simulate_input("long enough");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(*fake.choices.borrow(), [(false, true, true)]);
}

/// A click on a server whose session is kept signs in with it. When it has
/// ended the form has the name, says so and leaves the boxes as they were.
#[gpui::test]
fn an_ended_session_goes_back_to_the_form(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers.borrow_mut().push(SavedServer {
        session_only: true,
        ..remembered("home", "Home", "alice", true)
    });
    let ended = Err(FailureKind::SignInAgain.into());
    fake.replies.borrow_mut().push_back(ended);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    fake.calls.borrow_mut().clear();
    click(&mut vcx, "server-home");
    assert_eq!(fake.calls.borrow().as_slice(), ["come_back home 7"]);
    let (error, form) = vcx.read_entity(&view, |v, cx| (v.flow().error(), v.form_values(cx)));
    assert_eq!(error, Some(Key::ErrorSignInAgain));
    assert_eq!(form.1.as_ref(), "alice");
    assert_eq!(boxes(&view, &mut vcx), (false, true));
}

/// The row menu keeps the session of a server that is signed in to, and has
/// no such row where there is nothing to keep.
#[gpui::test]
fn the_menu_offers_auto_connect_for_a_running_sign_in(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers
        .borrow_mut()
        .extend([known("home", "Home", "al"), known("work", "Work", "bob")]);
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, _| {
            s.signed_in("home", "Home", session());
        });
    });
    let offered = |vcx: &mut VisualTestContext, key: &'static str| {
        vcx.read_entity(&view, |v, cx| v.can_auto_connect(key, cx))
    };
    assert!(offered(&mut vcx, "home"));
    assert!(!offered(&mut vcx, "work"));
    fake.servers.borrow_mut()[0].remembered = UserId::new(7);
    vcx.update(|_, cx| view.update(cx, |v, cx| v.set_server_auto_login("home", true, cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("auto-login-home").is_some());
}
