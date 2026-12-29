//! Dragging a DM tab along the row (UI-12).

use gpui::{Modifiers, MouseButton, Pixels, Point, TestAppContext, point, px, size};
use owncord_client::types::ChannelId;

use super::{DM, Rig, ch, open};

/// From one tab's left edge to the next one's.
const STEP: f32 = 178.;

fn dm(n: i64) -> ChannelId {
    ch(DM + n)
}

/// A rig with the tabs of the DMs `count - 1` down to 0, from the left.
fn with_tabs(cx: &mut TestAppContext, width: f32, count: i64) -> Rig {
    let mut r = open(cx, size(px(width), px(720.)), count);
    for n in 0..count {
        r.open_tab(n);
    }
    r.nav(|n| n.minimise_dm());
    r
}

fn hold(r: &mut Rig, to: Point<Pixels>) {
    r.vcx
        .simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    r.vcx.run_until_parked();
}

/// Presses `tab` and moves it by `dx`; returns where the pointer is.
fn pick_up(r: &mut Rig, tab: &'static str, dx: f32) -> Point<Pixels> {
    let from = r.bounds(tab).center();
    let none = Modifiers::none();
    r.vcx.simulate_mouse_move(from, None, none);
    r.vcx.simulate_mouse_down(from, MouseButton::Left, none);
    hold(r, from + point(px(8.), px(0.)));
    let to = from + point(px(8. + dx), px(0.));
    hold(r, to);
    to
}

fn let_go(r: &mut Rig, at: Point<Pixels>) {
    r.vcx
        .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    r.vcx.run_until_parked();
}

/// The others make room while the tab is held, the popup of a tab goes along
/// with it, and the release keeps the order, also off the row, without being
/// a click.
#[gpui::test]
fn a_dragged_tab_takes_its_new_place(cx: &mut TestAppContext) {
    let mut r = with_tabs(cx, 1280., 3);
    r.click("dm-tab-0");
    let (first, last) = (r.bounds("dm-tab-0"), r.bounds("dm-tab-2"));
    let at = pick_up(&mut r, "dm-tab-0", 2. * STEP);
    assert_eq!(r.bounds("dm-tab-landing"), last);
    assert!(r.drawn("dm-tab-drag"), "it floats under the pointer");
    assert_eq!(r.bounds("dm-tab-0"), first, "the next one moved up");
    assert!((r.bounds("dm-popup").right() - last.right()).abs() < px(1.));
    assert_eq!(r.tabs(), [dm(2), dm(1), dm(0)], "not kept yet");

    let_go(&mut r, at - point(px(0.), px(200.)));
    assert_eq!(r.tabs(), [dm(1), dm(0), dm(2)]);
    assert_eq!(r.open_dm(), Some(dm(2)), "the release is no click");
    assert!(!r.drawn("dm-tab-landing") && !r.drawn("dm-tab-drag"));

    // Past the start it stays in the first place.
    let at = pick_up(&mut r, "dm-tab-2", -900.);
    let_go(&mut r, at);
    assert_eq!(r.tabs(), [dm(2), dm(1), dm(0)]);
    // The next click is a click again.
    r.click("dm-tab-1");
    assert_eq!(r.open_dm(), Some(dm(1)));
}

/// Edge case: the row changes under the drag. A new tab comes in and the
/// held one stays under the pointer; once the held one closes, the drag is
/// over and the rest keeps its order.
#[gpui::test]
fn a_drag_goes_on_when_a_tab_comes_in_and_ends_when_its_own_closes(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 4);
    for n in 0..3 {
        r.open_tab(n);
    }
    r.nav(|n| n.minimise_dm());
    let at = pick_up(&mut r, "dm-tab-0", STEP);
    r.nav(|n| n.add_dm_tab(dm(3)));
    r.vcx.run_until_parked();
    assert!(r.drawn("dm-tab-landing"));
    hold(&mut r, at);
    let_go(&mut r, at);
    assert_eq!(r.tabs(), [dm(3), dm(1), dm(2), dm(0)]);

    let at = pick_up(&mut r, "dm-tab-2", -STEP);
    r.nav(|n| n.close_dm_tabs(&[dm(2)]));
    r.vcx.run_until_parked();
    assert!(!r.drawn("dm-tab-landing") && !r.drawn("dm-tab-drag"));
    let_go(&mut r, at);
    assert_eq!(r.tabs(), [dm(3), dm(1), dm(0)]);
}

/// A click that wobbles is still a click, on the tab and on its x.
#[gpui::test]
fn a_shaky_click_is_a_click(cx: &mut TestAppContext) {
    let mut r = with_tabs(cx, 1280., 2);
    let wobble = |r: &mut Rig, name: &'static str| {
        let at = r.bounds(name).center();
        let none = Modifiers::none();
        r.vcx.simulate_mouse_move(at, None, none);
        r.vcx.simulate_mouse_down(at, MouseButton::Left, none);
        for dx in [3., 4.] {
            hold(r, at + point(px(dx), px(0.)));
        }
        let_go(r, at + point(px(4.), px(0.)));
    };
    wobble(&mut r, "dm-tab-1");
    assert_eq!(r.open_dm(), Some(dm(0)));
    assert_eq!(r.tabs(), [dm(1), dm(0)]);
    wobble(&mut r, "dm-tab-close-1");
    assert_eq!(r.tabs(), [dm(1)]);
}

/// A quick drag whose first move is already past the next tab.
#[gpui::test]
fn one_quick_move_is_a_drag(cx: &mut TestAppContext) {
    let mut r = with_tabs(cx, 1280., 3);
    let (from, to) = (r.bounds("dm-tab-0").center(), r.bounds("dm-tab-2").center());
    let none = Modifiers::none();
    r.vcx.simulate_mouse_move(from, None, none);
    r.vcx.simulate_mouse_down(from, MouseButton::Left, none);
    hold(&mut r, to);
    assert_eq!(r.bounds("dm-tab-drag").center().x, to.x);
    let_go(&mut r, to);
    assert_eq!(r.tabs(), [dm(1), dm(0), dm(2)]);
    assert_eq!(r.open_dm(), None);
}

/// Edge case: the tabs behind "+N" stay there, in their order.
#[gpui::test]
fn a_drag_stays_among_the_tabs_that_show(cx: &mut TestAppContext) {
    let mut r = with_tabs(cx, 1000., 6);
    assert!(r.drawn("dm-tab-2") && !r.drawn("dm-tab-3"));
    let at = pick_up(&mut r, "dm-tab-0", 5. * STEP);
    let_go(&mut r, at);
    assert_eq!(r.tabs(), [dm(4), dm(3), dm(5), dm(2), dm(1), dm(0)]);
}

/// Escape and a release that never came put the tabs back, and that Escape
/// leaves the popup open.
#[gpui::test]
fn a_stopped_drag_puts_the_tabs_back(cx: &mut TestAppContext) {
    let mut r = with_tabs(cx, 1280., 3);
    r.click("dm-tab-0");
    let kept = r.tabs();
    let at = pick_up(&mut r, "dm-tab-0", STEP);
    r.vcx.simulate_keystrokes("escape");
    r.vcx.run_until_parked();
    assert!(!r.drawn("dm-tab-landing"));
    assert_eq!(r.open_dm(), Some(dm(2)), "it stopped the drag only");
    let_go(&mut r, at);
    assert_eq!((r.tabs(), r.open_dm()), (kept.clone(), Some(dm(2))));

    let at = pick_up(&mut r, "dm-tab-0", STEP);
    r.vcx.simulate_mouse_move(at, None, Modifiers::none());
    r.vcx.run_until_parked();
    assert!(!r.drawn("dm-tab-landing"));
    let_go(&mut r, at);
    assert_eq!(r.tabs(), kept);
}
