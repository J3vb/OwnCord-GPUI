//! The DM popup's click away and resize (UI-12).

use gpui::{AppContext as _, Pixels, TestAppContext, px, size};

use super::{DM, Rig, ch, open};

/// Presses `button` at `p`, moves to `to` with it held and lets go there.
fn drag(r: &mut Rig, p: gpui::Point<Pixels>, to: gpui::Point<Pixels>) {
    let none = gpui::Modifiers::none();
    r.vcx.simulate_mouse_move(p, None, none);
    r.vcx.simulate_mouse_down(p, gpui::MouseButton::Left, none);
    r.vcx
        .simulate_mouse_move(to, Some(gpui::MouseButton::Left), none);
    r.vcx.simulate_mouse_up(to, gpui::MouseButton::Left, none);
    r.vcx.run_until_parked();
}

/// The size kept for the server shown.
fn kept(r: &mut Rig) -> Option<(u32, u32)> {
    r.vcx.read_entity(&r.models, |m, cx| {
        let server = m.server_key(m.navigator.read(cx).session()?, cx)?;
        m.layout.read(cx).dm_popup(server)
    })
}

fn size_of(r: &mut Rig, name: &'static str) -> (f32, f32) {
    let b = r.bounds(name);
    (f32::from(b.size.width), f32::from(b.size.height))
}

/// A press anywhere else minimises the popup; its own tab and the Direct
/// button keep their own click (no minimise-then-reopen), another tab
/// still switches, and a press inside the popup does nothing.
#[gpui::test]
fn a_click_away_minimises_the_popup(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 2);
    r.open_tab(0);
    r.open_tab(1);
    assert_eq!(r.open_dm(), Some(ch(DM + 1)));

    // Inside the popup: nothing.
    let title = r.bounds("dm-popup-title");
    r.click_at(title.center());
    assert_eq!(
        r.open_dm(),
        Some(ch(DM + 1)),
        "a press inside is no click away"
    );

    // The main pane: minimised, the tabs stay.
    let main = r.bounds("main-pane");
    r.click_at(main.origin + gpui::point(px(40.), px(40.)));
    assert_eq!(r.open_dm(), None);
    assert!(!r.drawn("dm-popup"));
    assert_eq!(r.tabs().len(), 2);

    // Its own tab: one click shows, the next minimises (not minimise and
    // then show again).
    r.click("dm-tab-0");
    assert_eq!(r.open_dm(), Some(ch(DM + 1)));
    r.click("dm-tab-0");
    assert_eq!(
        r.open_dm(),
        None,
        "the press on the tab is not a click away"
    );

    // Another tab switches the popup.
    r.click("dm-tab-0");
    r.click("dm-tab-1");
    assert_eq!(r.open_dm(), Some(ch(DM)));

    // The Direct button opens its panel and leaves the popup; a second
    // click closes the panel, again leaving the popup.
    r.click("direct-button");
    assert!(r.drawn("direct-panel"));
    assert_eq!(r.open_dm(), Some(ch(DM)), "the button is not a click away");
    r.click("direct-button");
    assert!(!r.drawn("direct-panel"));
    assert_eq!(r.open_dm(), Some(ch(DM)));
    // A press in the open panel does not minimise either.
    r.click("direct-button");
    let panel = r.bounds("direct-panel");
    r.click_at(panel.origin + gpui::point(px(160.), px(30.)));
    assert_eq!(r.open_dm(), Some(ch(DM)));
}

/// The "+N" button and its menu are not clicks away either.
#[gpui::test]
fn the_plus_n_button_and_menu_do_not_minimise_the_popup(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1000.), px(720.)), 6);
    for n in 0..6 {
        r.open_tab(n);
    }
    let shown = r.open_dm();
    assert!(shown.is_some());
    r.click("dm-tabs-more");
    assert!(r.drawn("dm-more-menu"));
    assert_eq!(r.open_dm(), shown, "the +N button is not a click away");
    let menu = r.bounds("dm-more-menu");
    r.click_at(menu.origin + gpui::point(px(150.), px(8.)));
    assert_eq!(r.open_dm(), shown, "nor is its menu");
}

/// Dragging the top-left corner grows the popup up and to the left, held
/// at the room the page has; the size is kept; a press that does not move
/// changes nothing.
#[gpui::test]
fn dragging_the_corner_grows_the_popup_within_the_page(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let before = r.bounds("dm-popup");
    assert_eq!(size_of(&mut r, "dm-popup"), (380., 470.));
    let corner = r.bounds("dm-resize-corner").center();

    // A plain press keeps the default.
    drag(&mut r, corner, corner);
    assert_eq!(size_of(&mut r, "dm-popup"), (380., 470.));
    assert_eq!(kept(&mut r), None);

    drag(&mut r, corner, corner + gpui::point(px(-100.), px(-60.)));
    let grown = r.bounds("dm-popup");
    assert_eq!(size_of(&mut r, "dm-popup"), (480., 530.));
    assert!(
        (grown.right() - before.right()).abs() < px(0.5)
            && (grown.bottom() - before.bottom()).abs() < px(0.5),
        "anchored at the bottom-right"
    );
    assert_eq!(kept(&mut r), Some((480, 530)));

    // Dragging far past the page: up to 8 px from the left edge of the
    // page and just under the top bar.
    let corner = r.bounds("dm-resize-corner").center();
    drag(&mut r, corner, corner + gpui::point(px(-3000.), px(-3000.)));
    let max = r.bounds("dm-popup");
    let top_bar = r.bounds("top-bar");
    assert!(
        (max.origin.x - px(8.)).abs() < px(0.5),
        "8 px from the page's edge: {max:?}"
    );
    assert!(
        max.origin.y >= top_bar.bottom(),
        "under the top bar: {max:?}"
    );
    // The page less the bars, their gaps and 8 px: 720 - 74 - 52 - 8.
    assert!(
        (f32::from(max.size.height) - 586.).abs() < 1.5,
        "the page less both bars and 8 px: {max:?}"
    );

    // Shrinking back past the start stops at the default.
    let corner = r.bounds("dm-resize-corner").center();
    drag(&mut r, corner, corner + gpui::point(px(3000.), px(3000.)));
    assert_eq!(size_of(&mut r, "dm-popup"), (380., 470.));
}

/// An edge handle owns one side; the size is per server and stays across
/// a minimise and a smaller window, which only draws it smaller.
#[gpui::test]
fn the_edges_resize_one_side_and_a_small_window_only_draws_it_smaller(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let top = r.bounds("dm-resize-top").center();
    drag(&mut r, top, top + gpui::point(px(-80.), px(-70.)));
    assert_eq!(
        size_of(&mut r, "dm-popup"),
        (380., 540.),
        "the top edge: height only"
    );
    let left = r.bounds("dm-resize-left").center();
    drag(&mut r, left, left + gpui::point(px(-90.), px(40.)));
    assert_eq!(
        size_of(&mut r, "dm-popup"),
        (470., 540.),
        "the left edge: width only"
    );

    // Minimised and shown again: the size is still there.
    r.nav(|n| n.minimise_dm());
    r.click("dm-tab-0");
    assert_eq!(size_of(&mut r, "dm-popup"), (470., 540.));

    // A window with less room draws it smaller; widening brings it back.
    r.vcx.simulate_resize(size(px(900.), px(560.)));
    r.vcx.run_until_parked();
    let (w, h) = size_of(&mut r, "dm-popup");
    assert_eq!(w, 470.);
    assert!(
        (240. ..470.).contains(&h),
        "drawn smaller, not under the floor: {h}"
    );
    assert_eq!(kept(&mut r), Some((470, 540)), "the choice is kept");
    r.vcx.simulate_resize(size(px(1280.), px(720.)));
    r.vcx.run_until_parked();
    assert_eq!(size_of(&mut r, "dm-popup"), (470., 540.));
}

/// Arrow keys on a focused handle step by 16 px (64 with Shift): Left and
/// Up grow, Right and Down shrink; Home is the default.
#[gpui::test]
fn the_handles_take_arrow_keys_and_home(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let corner = r.bounds("dm-resize-corner").center();
    // Focus the corner with a press.
    drag(&mut r, corner, corner);

    r.vcx.simulate_keystrokes("left");
    assert_eq!(size_of(&mut r, "dm-popup"), (396., 470.));
    r.vcx.simulate_keystrokes("up");
    assert_eq!(size_of(&mut r, "dm-popup"), (396., 486.));
    r.vcx.simulate_keystrokes("shift-left");
    assert_eq!(size_of(&mut r, "dm-popup"), (460., 486.));
    r.vcx.simulate_keystrokes("shift-up");
    assert_eq!(size_of(&mut r, "dm-popup"), (460., 550.));
    r.vcx.simulate_keystrokes("right");
    r.vcx.simulate_keystrokes("down");
    assert_eq!(size_of(&mut r, "dm-popup"), (444., 534.));
    r.vcx
        .simulate_keystrokes("shift-down shift-down shift-down shift-down shift-down");
    assert_eq!(
        size_of(&mut r, "dm-popup"),
        (444., 470.),
        "never under the default"
    );
    assert_eq!(kept(&mut r), Some((444, 470)));

    r.vcx.simulate_keystrokes("home");
    assert_eq!(size_of(&mut r, "dm-popup"), (380., 470.));
    assert_eq!(kept(&mut r), None, "the default is not a choice");
    assert!(r.drawn("dm-popup"), "the keys did not minimise it");
}

/// Escape during a drag minimises the popup and drops the drag: the size
/// it reached is not kept, and the popup comes back at its own size.
#[gpui::test]
fn escape_during_a_drag_drops_the_drag(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let corner = r.bounds("dm-resize-corner").center();
    let none = gpui::Modifiers::none();
    let to = corner + gpui::point(px(-100.), px(-60.));
    r.vcx.simulate_mouse_move(corner, None, none);
    r.vcx
        .simulate_mouse_down(corner, gpui::MouseButton::Left, none);
    r.vcx
        .simulate_mouse_move(to, Some(gpui::MouseButton::Left), none);
    r.vcx.run_until_parked();
    assert_eq!(size_of(&mut r, "dm-popup"), (480., 530.));

    r.vcx.simulate_keystrokes("escape");
    assert!(!r.drawn("dm-popup"));
    r.vcx.simulate_mouse_up(to, gpui::MouseButton::Left, none);
    r.vcx.run_until_parked();
    assert_eq!(kept(&mut r), None);

    r.open_tab(0);
    assert_eq!(size_of(&mut r, "dm-popup"), (380., 470.));
    assert_eq!(kept(&mut r), None);
}

/// A double click on a handle goes back to the default size, as Home does;
/// it leaves no drag behind.
#[gpui::test]
fn a_double_click_on_a_handle_resets_the_size(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let corner = r.bounds("dm-resize-corner").center();
    drag(&mut r, corner, corner + gpui::point(px(-100.), px(-60.)));
    assert_eq!(size_of(&mut r, "dm-popup"), (480., 530.));

    let corner = r.bounds("dm-resize-corner").center();
    for click_count in 1..=2 {
        r.vcx.simulate_event(gpui::MouseDownEvent {
            position: corner,
            button: gpui::MouseButton::Left,
            modifiers: gpui::Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        r.vcx.simulate_event(gpui::MouseUpEvent {
            position: corner,
            button: gpui::MouseButton::Left,
            modifiers: gpui::Modifiers::none(),
            click_count,
        });
    }
    r.vcx.run_until_parked();
    assert_eq!(size_of(&mut r, "dm-popup"), (380., 470.));
    assert_eq!(kept(&mut r), None);
    r.vcx.simulate_mouse_move(
        corner + gpui::point(px(-50.), px(-50.)),
        None,
        gpui::Modifiers::none(),
    );
    r.vcx.run_until_parked();
    assert_eq!(size_of(&mut r, "dm-popup"), (380., 470.));
}

/// The size chosen in an earlier run is the popup's first one, on the server
/// it was chosen on only.
#[gpui::test]
fn the_size_comes_back_at_the_next_start(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    let models = r.models.clone();
    r.vcx.update(|_, cx| {
        let layout = models.read(cx).layout.clone();
        layout.update(cx, |l, _| {
            assert!(l.set_dm_popup("chat.example:8443", Some((480, 530))));
            assert!(l.set_dm_popup("club:8443", Some((500, 600))));
        });
    });
    r.open_tab(0);
    assert_eq!(size_of(&mut r, "dm-popup"), (480., 530.));
}
