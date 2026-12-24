//! Where a refusal shows and how long it stays.

use gpui::{Bounds, Pixels, ScrollDelta, ScrollEvent, point};

use super::*;

const LOW: Pixels = px(300.);

fn bounds(vcx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    vcx.debug_bounds(name)
        .unwrap_or_else(|| panic!("no {name}"))
}

/// Turns the wheel far down over `at`.
fn scroll_down(vcx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    vcx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(-2000.))),
        ..Default::default()
    });
    vcx.run_until_parked();
}

/// In a window too low for the form its error scrolls into view, also the
/// same one again.
#[gpui::test]
fn the_error_of_a_low_form_comes_into_view(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.simulate_resize(size(px(1000.), LOW));
    vcx.run_until_parked();
    for _ in 0..2 {
        scroll_down(&mut vcx, point(px(700.), px(150.)));
        if let Some(b) = vcx.debug_bounds("connect-error") {
            assert!(b.bottom() < px(0.), "out of view: {b:?}");
        }
        vcx.update(|w, cx| view.update(cx, |v, cx| v.submit(w, cx)));
        vcx.run_until_parked();
        let b = bounds(&mut vcx, "connect-error");
        assert!(b.top() >= px(0.) && b.bottom() <= LOW, "{b:?}");
    }
}

/// The same in the register dialog, for its own checks and for what the
/// server says.
#[gpui::test]
fn the_error_of_a_low_dialog_comes_into_view(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.registrations.set(takes(RegistrationMode::Open));
    fake.replies.borrow_mut().push_back(Err(StepFailure {
        kind: FailureKind::InvalidInput,
        said: Some(owncord_client::RefusalText {
            message: Some("too easy to guess".into()),
            ..Default::default()
        }),
    }));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.simulate_resize(size(px(1000.), LOW));
    let in_view = |vcx: &mut VisualTestContext, name| {
        let (body, line) = (bounds(vcx, "dialog-body"), bounds(vcx, name));
        assert!(
            line.top() >= body.top() && line.bottom() <= body.bottom(),
            "{name}: {line:?} in {body:?}"
        );
    };
    register(&view, &mut vcx, ["h", "alice", "short", ""]);
    in_view(&mut vcx, "register-hint-bad");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    register(&view, &mut vcx, ["h", "alice", "long enough", ""]);
    in_view(&mut vcx, "dialog-error");
}

/// A refused name or address stays marked until it changes: the change the
/// kit reports after an Enter is none.
#[gpui::test]
fn the_error_of_a_server_dialog_goes_with_the_next_letter(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers
        .borrow_mut()
        .push(saved("home", "Home", "alice"));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|w, cx| view.update(cx, |v, cx| v.open_add_server(w, cx)));
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("home");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("server-refused").is_some());
    vcx.simulate_input("r");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("server-refused").is_none());
}

/// Only an address that is none is called one.
#[test]
fn each_refusal_of_the_list_has_its_text() {
    use feat_connect::servers::add_error_text;
    for (why, text) in [
        (ProfileError::Address, Key::ServersAddInvalidHost),
        (ProfileError::Invalid, Key::ServersAddLongName),
        (ProfileError::Duplicate, Key::ServersAddDuplicate),
        (ProfileError::Full, Key::ServersAddFull),
    ] {
        assert_eq!(add_error_text(why), text);
    }
}
