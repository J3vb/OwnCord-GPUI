//! The saved servers: how they are, and what the launch does to the list.

use super::*;

const UP: ServerHealth = ServerHealth::Up {
    online: Some(4),
    latency: Duration::from_millis(20),
};

/// Edge case: a server above that never answers holds up nobody below it.
#[gpui::test]
fn a_silent_server_holds_up_no_other(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers
        .borrow_mut()
        .extend([saved("old", "Old", ""), saved("home", "Home", "")]);
    fake.silent.borrow_mut().push("old:8443".into());
    fake.health.borrow_mut().insert("home:8443".into(), UP);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    let line = |vcx: &mut VisualTestContext, key| vcx.read_entity(&view, |v, _| v.health_line(key));
    assert!(line(&mut vcx, "home").is_some());
    assert_eq!(line(&mut vcx, "old"), None);
}

/// A server that was just added says at once how it is.
#[gpui::test]
fn an_added_server_is_asked_at_once(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.health.borrow_mut().insert("lab:8443".into(), UP);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    let add = |v: &mut ConnectView, w: &mut gpui::Window, cx: &mut gpui::Context<ConnectView>| {
        v.open_add_server(w, cx);
        v.add_server("Lab", "lab", w, cx).unwrap();
    };
    vcx.update(|w, cx| view.update(cx, |v, cx| add(v, w, cx)));
    vcx.run_until_parked();
    assert!(vcx.read_entity(&view, |v, _| v.health_line("lab").is_some()));
}

/// While the user is busy here, a server of the launch comes up: the button
/// back to it appears, and no row moves for it.
#[gpui::test]
fn the_rows_stay_where_they_are_when_a_server_comes_up(cx: &mut TestAppContext) {
    let fake = launching(
        &["home", "work"],
        [
            ("home", 2, signed_in_to("home", 1)),
            ("work", 60, signed_in_to("work", 2)),
        ],
    );
    let (_view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.simulate_input("chat");
    vcx.run_until_parked();
    let row = |vcx: &mut VisualTestContext| vcx.debug_bounds("server-work").unwrap().top();
    let before = row(&mut vcx);
    assert!(vcx.debug_bounds("back-to-server").is_none());
    wait(&mut vcx, 2);
    assert!(vcx.debug_bounds("back-to-server").is_some());
    assert_eq!(row(&mut vcx), before);
}

/// The message about a server of the launch that needs the user stays when
/// another server is shown, and goes once the user is signed in there.
#[gpui::test]
fn the_message_of_the_launch_stays_until_it_is_done(cx: &mut TestAppContext) {
    let fake = launching(
        &["home", "work"],
        [
            ("home", 0, signed_in_to("home", 1)),
            ("work", 0, Some(Ok(BackendStep::NeedsTotp))),
        ],
    );
    let (_view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    let told = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| owncord_ui::toast::shown(cx).len())
    };
    assert_eq!(told(&mut vcx), 1);
    // What the window does when another server is shown.
    vcx.update(|_, cx| owncord_ui::toast::clear(cx));
    assert_eq!(told(&mut vcx), 1);
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.signed_in("work", "Work", SessionId::new(2).unwrap());
            cx.notify();
        });
    });
    assert_eq!(told(&mut vcx), 0);
}

/// The question before a server is removed is the one of its tab: Enter does
/// not remove it, and it says when the server is open.
#[gpui::test]
fn removing_a_server_asks_as_its_tab_does(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers
        .borrow_mut()
        .extend([saved("home", "Home", ""), saved("work", "Work", "")]);
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, _| {
            s.signed_in("home", "Home", session());
        });
    });
    let ask = |vcx: &mut VisualTestContext, key| {
        vcx.update(|w, cx| view.update(cx, |v, cx| v.ask_remove_server(key, w, cx)));
        vcx.run_until_parked();
    };
    ask(&mut vcx, "work");
    assert!(vcx.debug_bounds("remove-server-line-1").is_none());
    testing::press(&mut vcx, "enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("remove-server-confirm").is_none());
    assert_eq!(fake.servers.borrow().len(), 2);

    ask(&mut vcx, "home");
    assert!(vcx.debug_bounds("remove-server-line-1").is_some());
    click(&mut vcx, "remove-server-confirm");
    assert_eq!(fake.servers.borrow().len(), 1);
}

/// The screen is kept while a server is open: servers imported in Settings
/// meanwhile are listed when it shows again, and the answered card is gone.
#[gpui::test]
fn the_list_is_read_again_when_the_screen_comes_back(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        offer: RefCell::new(vec![offered("home.example", "Home")]),
        ..Fake::default()
    });
    fake.health
        .borrow_mut()
        .insert("home.example:8443".into(), ServerHealth::Unreachable);
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    assert_eq!(card(&view, &mut vcx), ImportCard::Offer);
    let navigator = vcx.read_entity(&models, |m, _| m.navigator.clone());
    navigator.update(&mut vcx, |n, cx| {
        n.open_server(session());
        cx.notify();
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| Shared(Rc::clone(&fake)).import_now(cx).detach());
    // A server added in the current client since the start.
    fake.offer.borrow_mut().push(offered("new.example", "New"));
    navigator.update(&mut vcx, |n, cx| {
        n.show_connect();
        cx.notify();
    });
    vcx.run_until_parked();
    assert_eq!(vcx.read_entity(&view, |v, _| v.saved_servers().len()), 1);
    assert_eq!(card(&view, &mut vcx), ImportCard::Hidden);
    assert!(vcx.read_entity(&view, |v, _| v.health_line("home.example").is_some()));
    let offer = vcx.read_entity(&view, |v, _| v.import_offer().len());
    assert_eq!(offer, 2, "the offer lists what an import would take now");
}

const LOCAL: &str = "localhost:8443";

/// While nothing is saved the list has one row, for a server on this
/// computer: it says how that server is, and a click fills in its address.
#[gpui::test]
fn an_empty_list_offers_the_server_of_this_computer(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.health.borrow_mut().insert(LOCAL.into(), UP);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    assert!(vcx.read_entity(&view, |v, _| v.health_line(LOCAL).is_some()));
    let values = |vcx: &mut VisualTestContext| {
        let (host, name) = vcx.read_entity(&view, |v, cx| v.form_values(cx));
        (host.to_string(), name.to_string())
    };
    vcx.simulate_input("elsewhere");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("alice");
    click(&mut vcx, "server-localhost:8443");
    assert_eq!(values(&mut vcx), (LOCAL.into(), "alice".into()));
    assert!(calls(&fake).is_empty(), "nobody is signed in");

    // The keyboard is in the password: the name is there already.
    vcx.simulate_input("hunter2");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(calls(&fake), ["sign_in localhost:8443 alice hunter2"]);
}

/// The row is not a saved server, and it goes once there is one.
#[gpui::test]
fn the_row_of_this_computer_goes_once_a_server_is_saved(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("server-localhost:8443").is_some());
    assert_eq!(vcx.read_entity(&view, |v, _| v.saved_servers().len()), 0);

    vcx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.open_add_server(w, cx);
            v.add_server("Lab", "lab", w, cx).unwrap();
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("server-lab").is_some());
    assert!(vcx.debug_bounds("server-localhost:8443").is_none());
}

/// The row asks again once its certificate is trusted, and when it is back
/// because the last saved server was removed.
#[gpui::test]
fn the_row_of_this_computer_asks_again(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.health
        .borrow_mut()
        .insert(LOCAL.into(), ServerHealth::Untrusted);
    fake.replies.borrow_mut().extend([
        Ok(BackendStep::Certificate(CertPrompt {
            host: LOCAL.into(),
            fingerprint: "AA:BB".into(),
            previous: None,
        })),
        Err(FailureKind::Server.into()),
    ]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    let line = |vcx: &mut VisualTestContext| vcx.read_entity(&view, |v, _| v.health_line(LOCAL));
    let before = line(&mut vcx);
    assert!(before.is_some());
    sign_in_by_keyboard(&mut vcx);
    fake.health.borrow_mut().insert(LOCAL.into(), UP);
    vcx.update(|w, cx| view.update(cx, |v, cx| v.trust_certificate(w, cx)));
    vcx.run_until_parked();
    assert_ne!(line(&mut vcx), before);

    let fake = Rc::new(Fake::default());
    fake.health.borrow_mut().insert(LOCAL.into(), UP);
    fake.servers.borrow_mut().push(saved("home", "Home", ""));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    let line = |vcx: &mut VisualTestContext| vcx.read_entity(&view, |v, _| v.health_line(LOCAL));
    assert_eq!(line(&mut vcx), None);
    vcx.update(|w, cx| view.update(cx, |v, cx| v.remove_server("home", w, cx)));
    vcx.run_until_parked();
    assert!(line(&mut vcx).is_some());
}
