//! The question before a link opens (UI-140).

use super::*;

const NAMED: &str = "[the notes](https://notes.example.org/a)";

/// The shell with `text` as its second message, and where that text starts.
fn with_link(
    cx: &mut TestAppContext,
    text: &str,
) -> (VisualTestContext, gpui::Point<gpui::Pixels>) {
    let (vcx, _, at) = with_message(cx, text);
    (vcx, at)
}

/// [`with_link`] with the models, for a message that changes.
fn with_message(
    cx: &mut TestAppContext,
    text: &str,
) -> (
    VisualTestContext,
    Entity<ViewModels>,
    gpui::Point<gpui::Pixels>,
) {
    use owncord_client::types::{DeltaKind, Rev};
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| owncord_services::init_trusted_sites(Arc::default(), cx));
    let snapshot = DeltaKind::WindowSnapshot {
        window: WindowKey(ch(fixtures::GENERAL)),
        rev: Rev(9),
        rows: fixtures::messages_with(fixtures::GENERAL, &["plain words", text]),
        stale: false,
    };
    apply(&models, &mut vcx, 9, snapshot);
    let row = bounds(&mut vcx, "message-row-1");
    let at = gpui::point(row.left() + px(75.), row.top() + px(12.));
    (vcx, models, at)
}

fn follow(vcx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>) {
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
}

/// Presses and lets go of `key`: a focused button acts on the release.
fn tap(vcx: &mut VisualTestContext, key: &'static str) {
    let keystroke = gpui::Keystroke::parse(key).unwrap();
    vcx.simulate_keystrokes(key);
    vcx.simulate_event(gpui::KeyUpEvent { keystroke });
    vcx.run_until_parked();
}

/// The wait in which Go to site does nothing.
fn settle(vcx: &mut VisualTestContext) {
    vcx.executor().advance_clock(Duration::from_millis(600));
}

/// A named link asks: Enter and Escape stay, Go to site leaves, and a
/// ticked box trusts the site from then on, for the menu as for a click.
#[gpui::test]
fn a_named_link_asks_until_its_site_is_trusted(cx: &mut TestAppContext) {
    let (mut vcx, link) = with_link(cx, NAMED);
    for stay in ["enter", "escape"] {
        follow(&mut vcx, link);
        bounds(&mut vcx, "leaving-says");
        bounds(&mut vcx, "leaving-host");
        assert!(vcx.debug_bounds("leaving-doubt").is_none());
        tap(&mut vcx, stay);
        assert!(vcx.debug_bounds("leaving-dialog").is_none(), "{stay}");
        assert_eq!(vcx.opened_url(), None, "{stay}");
    }

    follow(&mut vcx, link);
    settle(&mut vcx);
    click(&mut vcx, "leaving-trust");
    click(&mut vcx, "leaving-go");
    assert!(vcx.debug_bounds("leaving-dialog").is_none());
    let url = "https://notes.example.org/a";
    assert_eq!(vcx.opened_url().as_deref(), Some(url));
    let sites = vcx.update(|_, cx| owncord_services::trusted_sites(cx));
    assert_eq!(sites.list(), ["notes.example.org".into()]);

    // Trusted: it opens at once.
    vcx.update(|_, cx| cx.open_url("about:blank"));
    follow(&mut vcx, link);
    assert!(vcx.debug_bounds("leaving-dialog").is_none());
    assert_eq!(vcx.opened_url().as_deref(), Some(url));

    // Not trusted any more: Open Link of the menu asks too.
    sites.forget("notes.example.org");
    vcx.simulate_mouse_down(link, gpui::MouseButton::Right, gpui::Modifiers::none());
    vcx.simulate_mouse_up(link, gpui::MouseButton::Right, gpui::Modifiers::none());
    vcx.run_until_parked();
    vcx.simulate_keystrokes("down down down enter");
    vcx.run_until_parked();
    bounds(&mut vcx, "leaving-dialog");
}

/// Edge case: the second press of a double click on a link neither answers
/// nor closes the question that the first one opened.
#[gpui::test]
fn a_double_click_on_a_link_asks_once_and_stays(cx: &mut TestAppContext) {
    let (mut vcx, link) = with_link(cx, NAMED);
    follow(&mut vcx, link);
    let go = bounds(&mut vcx, "leaving-go").center();
    for at in [link, go] {
        for event in [
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                position: at,
                click_count: 2,
                ..Default::default()
            }),
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                position: at,
                click_count: 2,
                ..Default::default()
            }),
        ] {
            vcx.update(|w, cx| w.dispatch_event(event, cx));
        }
        vcx.run_until_parked();
        bounds(&mut vcx, "leaving-dialog");
        assert_eq!(vcx.opened_url(), None);
    }
    settle(&mut vcx);
    click(&mut vcx, "leaving-go");
    assert_eq!(
        vcx.opened_url().as_deref(),
        Some("https://notes.example.org/a")
    );
}

/// The question says what is odd about a link, and an address with a user
/// name cannot be trusted.
#[gpui::test]
fn the_question_says_what_is_odd(cx: &mut TestAppContext) {
    for (text, says, trust) in [
        ("[bank.com](https://other.example/)", true, true),
        ("https://p\u{430}ypal.example/login", false, true),
        ("https://bank.example@other.example/", false, false),
    ] {
        let (mut vcx, link) = with_link(cx, text);
        follow(&mut vcx, link);
        assert!(vcx.debug_bounds("leaving-doubt").is_some(), "{text}");
        assert_eq!(vcx.debug_bounds("leaving-says").is_some(), says, "{text}");
        assert_eq!(vcx.debug_bounds("leaving-trust").is_some(), trust, "{text}");
    }
}

/// An edit closes what the reader opened: the next click opens the new
/// spoiler and does not follow the link in it.
#[gpui::test]
fn an_edit_closes_an_opened_spoiler(cx: &mut TestAppContext) {
    use owncord_client::types::DeltaKind;
    let (mut vcx, models, at) = with_message(cx, "||[the hint](https://a.example/)||");
    let asks = |vcx: &mut VisualTestContext| {
        follow(vcx, at);
        let asks = vcx.debug_bounds("leaving-dialog").is_some();
        tap(vcx, "escape");
        asks
    };
    assert!(!asks(&mut vcx), "the first click opens the spoiler");
    assert!(asks(&mut vcx));

    let texts = ["plain words", "||[the answer](https://a.example/)||"];
    let edited = Arc::clone(&fixtures::messages_with(fixtures::GENERAL, &texts)[1]);
    let window = WindowKey(ch(fixtures::GENERAL));
    let kind = DeltaKind::MessageReplaced {
        window,
        row: edited,
    };
    apply(&models, &mut vcx, 10, kind);
    assert!(!asks(&mut vcx), "closed again");
    assert!(asks(&mut vcx));
}
