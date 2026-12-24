//! The code step beside the server list: what ends it, and that no key gets
//! lost meanwhile.

use super::*;

/// A sign-in to the saved server Home that waits for its code; Work, Lab
/// (without a user name) and Home are in the list.
fn asking_for_a_code(cx: &mut TestAppContext) -> (Rc<Fake>, Asking) {
    let fake = Rc::new(Fake::default());
    fake.servers.borrow_mut().extend([
        saved_at("home", "Home", "alice"),
        saved_at("work", "Work", "bob"),
    ]);
    fake.replies
        .borrow_mut()
        .push_back(Ok(BackendStep::NeedsTotp));
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    click(&mut vcx, "server-home:8443");
    vcx.simulate_input("pw");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Totp);
    (fake, (view, models, vcx))
}

type Asking = (Entity<ConnectView>, Entity<ViewModels>, VisualTestContext);

/// A saved server whose key is the one of its address.
fn saved_at(host: &str, name: &str, username: &str) -> SavedServer {
    SavedServer {
        key: format!("{host}:8443"),
        ..saved(host, name, username)
    }
}

fn host(view: &Entity<ConnectView>, vcx: &mut VisualTestContext) -> String {
    let values = vcx.read_entity(view, |v, cx| v.form_values(cx));
    values.0.to_string()
}

/// A click on another server ends the code step and goes on with that one; a
/// click on the server that asks leaves the step as it is.
#[gpui::test]
fn another_server_ends_the_code_step(cx: &mut TestAppContext) {
    let (fake, (view, _, mut vcx)) = asking_for_a_code(cx);
    click(&mut vcx, "server-home:8443");
    assert_eq!(stage(&view, &mut vcx), Stage::Totp);
    vcx.simulate_input("12345");

    click(&mut vcx, "server-work:8443");
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    assert_eq!(
        fake.calls.borrow().last().map(String::as_str),
        Some("abandon")
    );
    assert_eq!(host(&view, &mut vcx), "work:8443");
    vcx.simulate_input("pw");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let last = calls(&fake).last().cloned();
    assert_eq!(last.as_deref(), Some("sign_in work:8443 bob pw"));
}

/// Edge case: a dialog opened and closed during the code step gives the
/// keyboard back to the code; renaming the server keeps the step, removing it
/// ends it.
#[gpui::test]
fn a_dialog_gives_the_keyboard_back_to_the_code(cx: &mut TestAppContext) {
    let (fake, (view, _, mut vcx)) = asking_for_a_code(cx);
    vcx.update(|w, cx| view.update(cx, |v, cx| v.open_add_server(w, cx)));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    vcx.simulate_input("123 ");
    let edit = |v: &mut ConnectView, w: &mut gpui::Window, cx: &mut gpui::Context<ConnectView>| {
        v.open_edit_server("home:8443", w, cx);
        v.edit_server("home:8443", "Homelab", "home:8443", w, cx)
            .unwrap();
    };
    vcx.update(|w, cx| view.update(cx, |v, cx| edit(v, w, cx)));
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Totp);
    assert_eq!(host(&view, &mut vcx), "home:8443");
    // With the space many apps show in a code.
    vcx.simulate_input("456");
    vcx.executor().advance_clock(Duration::from_millis(500));
    vcx.run_until_parked();
    assert_eq!(calls(&fake).last().map(String::as_str), Some("totp 123456"));

    let (fake, (view, _, mut vcx)) = asking_for_a_code(cx);
    vcx.update(|w, cx| view.update(cx, |v, cx| v.remove_server("home:8443", w, cx)));
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    assert!(fake.calls.borrow().contains(&"abandon".to_owned()));
}

/// "Add a server" from another tab does not wait behind the code form of the
/// server before; asking for that same server does not start over.
#[gpui::test]
fn a_new_wish_ends_the_code_step(cx: &mut TestAppContext) {
    let (fake, (view, models, mut vcx)) = asking_for_a_code(cx);
    let user = None;
    let same = OnConnect::SignIn(ComeBack {
        server: "home:8443".into(),
        user,
    });
    go_to(&models, &mut vcx, same);
    assert_eq!(stage(&view, &mut vcx), Stage::Totp);

    go_to(&models, &mut vcx, OnConnect::AddServer);
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    vcx.simulate_input("Lab");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("lab:8443");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(fake.servers.borrow().len(), 3, "its dialog was open");
}

/// The code form says which server asks, and that six digits need no Enter.
#[gpui::test]
fn the_code_form_names_its_server(cx: &mut TestAppContext) {
    let (_, (view, _, mut vcx)) = asking_for_a_code(cx);
    assert!(vcx.debug_bounds("totp-hint").is_some());
    let asks = vcx.update(|_, cx| view.update(cx, |v, cx| v.code_server(cx)));
    assert_eq!(asks.as_ref(), "Home");

    // Edge case: a server without a name goes by its address, which is not
    // for a stream.
    let fake = Rc::new(Fake::default());
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    sign_in_by_keyboard(&mut vcx);
    let mut asks = |on| {
        vcx.update(|_, cx| {
            owncord_ui::streamer::set(on, cx);
            view.read(cx).code_server(cx)
        })
    };
    assert_eq!(asks(false).as_ref(), "h");
    assert!(!asks(true).contains('h'));
}
