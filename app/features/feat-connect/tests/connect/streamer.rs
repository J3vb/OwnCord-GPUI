//! What streamer mode covers on the sign-in screen (UI-127).

use super::*;

/// While streaming the address of a saved server is under a bar and the field
/// shows dots; what goes to the server is the address itself.
#[gpui::test]
fn streamer_mode_covers_the_addresses(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers
        .borrow_mut()
        .push(saved("chat.example", "Friends", "alice"));
    let (_, _, mut vcx) = open(cx, Rc::clone(&fake));
    assert!(vcx.debug_bounds("streamer-cover").is_none());
    vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("streamer-cover").is_some());

    vcx.simulate_input("new.example");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("bob");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("p");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        fake.calls.borrow().first().map(String::as_str),
        Some("sign_in new.example bob p")
    );
}

/// A server that goes by its address is covered in the list, however the
/// address was typed; one with a name is not.
#[gpui::test]
fn streamer_mode_covers_a_server_named_by_its_address(cx: &mut TestAppContext) {
    for (name, covered) in [("", true), ("Friends", false)] {
        let fake = Rc::new(Fake::default());
        fake.servers.borrow_mut().push(SavedServer {
            address: "https://Chat.Example.org".into(),
            ..saved("chat.example.org", name, "alice")
        });
        let (_, _, mut vcx) = open(cx, fake);
        assert!(vcx.debug_bounds("server-name-cover").is_none());
        vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
        vcx.run_until_parked();
        let cover = vcx.debug_bounds("server-name-cover");
        assert_eq!(cover.is_some(), covered, "{name:?}");
        vcx.update(|_, cx| owncord_ui::streamer::set(false, cx));
    }
}

/// The fields for a recovery secret, a sign-in or recovery code and an
/// invite show dots while streaming, also when it starts with one open.
#[gpui::test]
fn streamer_mode_covers_what_lets_someone_in(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.registrations.set(takes(RegistrationMode::Invite));
    let (view, _, mut vcx) = open(cx, fake);
    vcx.simulate_input("chat.example");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("alice");
    vcx.update(|w, cx| view.update(cx, |v, cx| v.open_recover(w, cx)));
    vcx.run_until_parked();
    let secret = vcx.read_entity(&view, |v, cx| {
        let dialog = v.recover_dialog().expect("open");
        dialog.read(cx).first_field(cx)
    });
    vcx.simulate_input("kit-secret");
    vcx.run_until_parked();
    let shown = |vcx: &mut VisualTestContext| vcx.update(|_, cx| !secret.is_masked(cx));
    assert!(shown(&mut vcx));
    vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
    vcx.run_until_parked();
    assert!(!shown(&mut vcx));
    let typed = vcx.update(|_, cx| secret.value(cx));
    assert_eq!(typed.as_ref(), "kit-secret");

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    vcx.update(|w, cx| view.update(cx, |v, cx| v.open_register(w, cx)));
    vcx.run_until_parked();
    let (code, invite) = vcx.read_entity(&view, |v, cx| {
        let dialog = v.register_dialog().expect("open");
        (v.code_field_for_test(), dialog.read(cx).invite_field())
    });
    assert!(vcx.update(|_, cx| code.is_masked(cx) && invite.is_masked(cx)));
}

/// A server that goes by its address is covered in the notes of a sign-in and
/// where a launch needs the user.
#[gpui::test]
fn streamer_mode_covers_an_address_in_a_notice(cx: &mut TestAppContext) {
    let host = "chat.example.org";
    let Some(Ok(BackendStep::Connected(mut home))) = signed_in_to("home.example.org", 1) else {
        panic!()
    };
    home.notes = vec![SignInNote::PasswordNotSaved];
    let home = Some(Ok(BackendStep::Connected(home)));
    let asks = Some(Ok(BackendStep::NeedsTotp));
    let fake = launching(
        &["home.example.org", host],
        [("home.example.org", 0, home), (host, 0, asks)],
    );
    owncord_ui::testing::init(cx);
    cx.update(|cx| owncord_ui::streamer::set(true, cx));
    let (_view, _, mut vcx) = open(cx, fake);
    vcx.run_until_parked();
    let said = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    let said: Vec<_> = said.iter().map(|t| t.message.clone()).collect();
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(!said.iter().any(|t| t.contains("example")), "{said:?}");
}

/// An import names a server by its address when it has no other name.
#[gpui::test]
fn streamer_mode_covers_an_address_in_an_import(cx: &mut TestAppContext) {
    for (name, covered) in [("chat.example.org", true), ("Friends", false)] {
        let fake = Rc::new(Fake::default());
        let offer = offered("chat.example.org", name);
        fake.offer.borrow_mut().push(offer);
        let (_view, _, mut vcx) = open(cx, fake);
        vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("import-card").is_some());
        let cover = vcx.debug_bounds("server-name-cover");
        assert_eq!(cover.is_some(), covered, "{name}");
        vcx.update(|_, cx| owncord_ui::streamer::set(false, cx));
    }
}
