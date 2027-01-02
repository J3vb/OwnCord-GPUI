//! The sign-in screen in a window where the list and the form do not fit
//! side by side: one page, with the list folded over the form (UI-179).

use std::collections::BTreeSet;

use gpui::{
    Bounds, InteractiveElement as _, IntoElement, Pixels, Render, ScrollDelta, ScrollEvent, Size,
    Styled as _, div, point,
};

use super::*;

/// The smallest window, and the same one at 200 %.
const SMALLEST: Size<Pixels> = size(px(640.), px(480.));
const ZOOMED: Size<Pixels> = size(px(320.), px(240.));

/// All that the keyboard goes to from the list to the links.
const STOPS: [&str; 11] = [
    "server-fold",
    "logo",
    "host",
    "username",
    "password",
    "choices",
    "sign-in",
    "qr",
    "links",
    "settings",
    "add-server",
];

fn open_at(
    cx: &mut TestAppContext,
    fake: &Rc<Fake>,
    window: Size<Pixels>,
) -> (Entity<ConnectView>, VisualTestContext) {
    let (view, _, vcx) = open(cx, Rc::clone(fake));
    vcx.simulate_resize(window);
    vcx.run_until_parked();
    (view, vcx)
}

fn three_servers() -> Rc<Fake> {
    let fake = Rc::new(Fake::default());
    fake.servers.borrow_mut().extend([
        saved("home", "Home", "alice"),
        saved("club", "Club", ""),
        saved("lab", "Lab", ""),
    ]);
    fake
}

fn list_open(view: &Entity<ConnectView>, vcx: &mut VisualTestContext) -> bool {
    vcx.read_entity(view, |v, _| v.is_list_open())
}

fn press(vcx: &mut VisualTestContext, keys: &str) {
    vcx.simulate_keystrokes(keys);
    vcx.run_until_parked();
}

/// Turns the wheel over the page.
fn wheel(vcx: &mut VisualTestContext, delta: f32) {
    let page = vcx.debug_bounds("connect-panel").unwrap();
    vcx.simulate_event(ScrollEvent {
        position: page.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
        ..Default::default()
    });
    vcx.run_until_parked();
}

/// The smallest part of the page the keyboard is in, with its place.
fn part(
    view: &Entity<ConnectView>,
    vcx: &mut VisualTestContext,
) -> Option<(&'static str, Bounds<Pixels>)> {
    let names = vcx.update(|w, cx| view.read(cx).focused_parts(w, cx));
    let mut all: Vec<_> = (STOPS.into_iter())
        .filter(|s| names.iter().any(|n| n == s))
        .map(|s| (s, vcx.debug_bounds(s).expect("drawn")))
        .collect();
    all.sort_by_key(|(_, b)| f32::from(b.size.height) as i32);
    all.first().copied()
}

/// Tab goes round the page, and what it comes to scrolls into view, in full
/// and at 200 % too.
#[gpui::test]
fn tab_brings_every_control_into_view(cx: &mut TestAppContext) {
    for window in [SMALLEST, ZOOMED] {
        let (view, mut vcx) = open_at(cx, &three_servers(), window);
        let page = vcx.debug_bounds("connect-panel").unwrap();
        assert_eq!(page.size.width, window.width, "one page");
        let mut seen = BTreeSet::new();
        for _ in 0..16 {
            press(&mut vcx, "tab");
            let Some((name, at)) = part(&view, &mut vcx) else {
                continue;
            };
            assert!(
                at.top() >= page.top() && at.bottom() <= page.bottom(),
                "{name} at {window:?}: {at:?}"
            );
            assert!(
                at.left() >= page.left() && at.right() <= page.right(),
                "{name} at {window:?}: {at:?}"
            );
            seen.insert(name);
        }
        let mut all = BTreeSet::from(STOPS);
        all.remove("add-server");
        // The settings button stands beside the logo, or under the links.
        all.remove(if window == ZOOMED { "logo" } else { "settings" });
        assert_eq!(seen, all, "{window:?}");
    }
}

/// Without the keyboard: the wheel shows the page from its start to its end.
#[gpui::test]
fn the_wheel_goes_from_the_list_to_the_links(cx: &mut TestAppContext) {
    for window in [SMALLEST, ZOOMED] {
        let (_, mut vcx) = open_at(cx, &three_servers(), window);
        let page = vcx.debug_bounds("connect-panel").unwrap();
        for (delta, first, last) in [
            (-2000., "register-link", "recover-link"),
            (2000., "server-fold", "server-fold"),
        ] {
            wheel(&mut vcx, delta);
            for name in [first, last] {
                let at = vcx.debug_bounds(name).unwrap();
                assert!(
                    at.top() >= page.top() && at.bottom() <= page.bottom(),
                    "{name} at {window:?}: {at:?}"
                );
                assert!(
                    at.left() >= page.left() && at.right() <= page.right(),
                    "{name} at {window:?}: {at:?}"
                );
            }
        }
    }
}

/// Enter opens the list, Tab goes to its rows, and Enter picks one: the form
/// has it, the list is folded and names it.
#[gpui::test]
fn the_list_opens_and_picks_a_server_from_the_keyboard(cx: &mut TestAppContext) {
    for window in [SMALLEST, ZOOMED] {
        let (view, mut vcx) = open_at(cx, &three_servers(), window);
        assert!(vcx.debug_bounds("server-home").is_none(), "folded");
        while part(&view, &mut vcx).is_none_or(|(name, _)| name != "server-fold") {
            press(&mut vcx, "shift-tab");
        }
        testing::press(&mut vcx, "enter");
        assert!(list_open(&view, &mut vcx));
        for row in ["server-home", "server-club", "server-lab", "add-server"] {
            assert!(vcx.debug_bounds(row).is_some(), "{row}");
        }
        testing::press(&mut vcx, "enter");
        assert!(!list_open(&view, &mut vcx), "folded again");
        testing::press(&mut vcx, "enter");
        press(&mut vcx, "tab");
        testing::press(&mut vcx, "enter");
        assert!(!list_open(&view, &mut vcx));
        let (host, user) = vcx.read_entity(&view, |v, cx| v.form_values(cx));
        assert_eq!((&*host, &*user), ("home:8443", "alice"));
        assert_eq!(part(&view, &mut vcx).unwrap().0, "password");

        wheel(&mut vcx, 2000.);
        click(&mut vcx, "server-fold");
        assert!(vcx.debug_bounds("server-home").is_none(), "in the row");
        assert!(vcx.debug_bounds("server-club").is_some());
        click(&mut vcx, "server-club");
        assert!(!list_open(&view, &mut vcx));
        let (host, _) = vcx.read_entity(&view, |v, cx| v.form_values(cx));
        assert_eq!(&*host, "club:8443");
    }
}

/// The menu of the server in the form is in its opened row, so a single
/// saved one can be changed and removed too.
#[gpui::test]
fn a_single_server_has_its_menu(cx: &mut TestAppContext) {
    for window in [SMALLEST, ZOOMED] {
        let fake = Rc::new(Fake::default());
        (fake.servers.borrow_mut()).push(saved("home", "Home", "alice"));
        let (view, mut vcx) = open_at(cx, &fake, window);
        vcx.update(|w, cx| view.update(cx, |v, cx| v.pick_server("home", w, cx)));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("server-fold-menu").is_none(), "folded");
        // Its pick went to the password.
        wheel(&mut vcx, 2000.);
        click(&mut vcx, "server-fold");
        click(&mut vcx, "server-fold-menu");
        assert!(list_open(&view, &mut vcx), "its click is not the row's");
        // The last entry removes it.
        press(&mut vcx, "up enter");
        assert!(vcx.debug_bounds("remove-server-confirm").is_some());
    }
}

/// The settings are a click away in the smallest window too.
#[gpui::test]
fn the_settings_open_from_the_smallest_window(cx: &mut TestAppContext) {
    let (view, models, mut vcx) = open(cx, three_servers());
    vcx.simulate_resize(ZOOMED);
    vcx.run_until_parked();
    while part(&view, &mut vcx).is_none_or(|(name, _)| name != "settings") {
        press(&mut vcx, "shift-tab");
    }
    click(&mut vcx, "connect-settings");
    let open = vcx.update(|_, cx| models.read(cx).navigator.read(cx).settings().is_some());
    assert!(open);
}

/// Edge case: the error of a sign-in goes before the field that is missing.
#[gpui::test]
fn the_error_goes_before_the_field(cx: &mut TestAppContext) {
    let (view, mut vcx) = open_at(cx, &three_servers(), ZOOMED);
    vcx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.pick_server("home", w, cx);
            v.submit(w, cx);
        })
    });
    vcx.run_until_parked();
    let page = vcx.debug_bounds("connect-panel").unwrap();
    let at = vcx.debug_bounds("connect-error").expect("an error");
    assert!(
        at.top() >= page.top() && at.bottom() <= page.bottom(),
        "{at:?}"
    );
}

struct Below;

impl Render for Below {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "below-card".into())
            .h(px(60.))
            .w_full()
    }
}

/// What the app shows on a first start is a part of the page, under the
/// links; beside the list there is no place for it.
#[gpui::test]
fn a_first_start_has_its_card_under_the_links(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let (view, mut vcx) = open_at(cx, &fake, SMALLEST);
    vcx.update(|_, cx| {
        let card = cx.new(|_| Below);
        owncord_ui::sign_in::set_below_form(card.into(), cx);
        view.update(cx, |_, cx| cx.notify());
    });
    vcx.run_until_parked();
    let card = vcx.debug_bounds("below-card").unwrap();
    let link = vcx.debug_bounds("recover-link").unwrap();
    assert!(card.top() >= link.bottom(), "{card:?} {link:?}");
    assert!(vcx.debug_bounds("add-server").is_some(), "an empty list");
    assert!(vcx.debug_bounds("server-fold").is_none());

    vcx.simulate_resize(size(px(800.), px(480.)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("below-card").is_none());
}

/// Without a saved server there is nothing to fold: the row of this computer
/// stands over the form.
#[gpui::test]
fn the_server_of_this_computer_stands_over_the_form(cx: &mut TestAppContext) {
    for window in [SMALLEST, ZOOMED] {
        let (view, mut vcx) = open_at(cx, &Rc::new(Fake::default()), window);
        assert!(vcx.debug_bounds("server-fold").is_none());
        click(&mut vcx, "server-localhost:8443");
        let (host, _) = vcx.read_entity(&view, |v, cx| v.form_values(cx));
        assert_eq!(host, "localhost:8443", "{window:?}");
    }
}
