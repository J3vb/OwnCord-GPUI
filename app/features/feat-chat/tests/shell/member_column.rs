//! The groups of the member list that fold, and the width of its column
//! (UI-177).

use owncord_viewmodel::member_groups::GroupKind;

use super::row_keys::{press, tab_to};
use super::*;

const NONE: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};

/// A press on a group's header folds it and another one unfolds it, also by
/// keyboard, which stays on the header. A search shows whom it finds in a
/// folded group too.
#[gpui::test]
fn a_group_folds_and_stays_folded(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let shown = |vcx: &mut VisualTestContext| vcx.debug_bounds("member-3").is_some();
    let kept = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let m = models.read(cx);
            let server = m.server_key(session(), cx).unwrap();
            m.layout.read(cx).members_folded(server, &GroupKind::Online)
        })
    };
    assert!(shown(&mut vcx) && !kept(&mut vcx));
    click(&mut vcx, "member-group-online");
    assert!(!shown(&mut vcx) && kept(&mut vcx));

    click(&mut vcx, "member-search-open");
    vcx.simulate_input("heron");
    vcx.run_until_parked();
    assert!(shown(&mut vcx));
    assert!(vcx.debug_bounds("member-group-online").is_none(), "a label");
    press(&mut vcx, "escape");
    assert!(!shown(&mut vcx), "folded as before");

    tab_to(&shell, &mut vcx, "members");
    press(&mut vcx, "home enter");
    assert!(shown(&mut vcx) && !kept(&mut vcx));
    press(&mut vcx, "enter");
    assert!(!shown(&mut vcx) && kept(&mut vcx));
}

fn width(vcx: &mut VisualTestContext) -> Pixels {
    bounds(vcx, "member-list").size.width
}

fn kept(models: &Entity<ViewModels>, vcx: &mut VisualTestContext) -> Option<u32> {
    vcx.update(|_, cx| models.read(cx).layout.read(cx).member_width())
}

/// The list's left edge drags from 200 to 360 px and is kept once, when the
/// button comes up; a double click gives the default back.
#[gpui::test]
fn the_edge_drags_the_list(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert_eq!(width(&mut vcx), px(240.));
    let right = bounds(&mut vcx, "member-list").right();
    let from = bounds(&mut vcx, "member-list-edge").center();
    let left = MouseButton::Left;
    vcx.simulate_mouse_move(from, None, NONE);
    vcx.simulate_mouse_down(from, left, NONE);
    for (to, wide) in [(-60., 300.), (-400., 360.), (300., 200.), (-50., 290.)] {
        vcx.simulate_mouse_move(from + point(px(to), px(0.)), left, NONE);
        vcx.run_until_parked();
        assert_eq!(width(&mut vcx), px(wide));
    }
    assert_eq!(kept(&models, &mut vcx), None);
    vcx.simulate_mouse_up(from - point(px(50.), px(0.)), left, NONE);
    vcx.run_until_parked();
    assert_eq!(kept(&models, &mut vcx), Some(290));
    assert_eq!(width(&mut vcx), px(290.));
    assert_eq!(bounds(&mut vcx, "member-list").right(), right);

    let at = bounds(&mut vcx, "member-list-edge").center();
    vcx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: left,
        click_count: 2,
        ..Default::default()
    });
    vcx.simulate_mouse_up(at, left, NONE);
    vcx.run_until_parked();
    assert_eq!((kept(&models, &mut vcx), width(&mut vcx)), (None, px(240.)));
}

/// The arrow keys move the edge too. The people of a group stand in the same
/// column, and so does the list over the chat of a narrow window.
#[gpui::test]
fn the_edge_moves_with_the_keys(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let found = (0..40).any(|_| {
        press(&mut vcx, "tab left");
        width(&mut vcx) != px(240.)
    });
    assert!(found, "Tab reaches the edge");
    assert_eq!(kept(&models, &mut vcx), Some(256));
    press(&mut vcx, "shift-left shift-left");
    assert_eq!(width(&mut vcx), px(360.));
    press(&mut vcx, "home right");
    assert_eq!(width(&mut vcx), px(224.));
    press(&mut vcx, "shift-left shift-left shift-left right");
    assert_eq!(kept(&models, &mut vcx), Some(344));

    vcx.update(|_, cx| {
        let dms = vec![fixtures::group(71, "Hikers", Some(1), &[2, 3], "hello")];
        fixtures::set_dms(&models, session(), dms, cx);
        let n = models.read(cx).navigator.clone();
        n.update(cx, |n, cx| {
            n.open_channel(session(), ch(71));
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("group-panel").is_some());
    assert_eq!(width(&mut vcx), px(344.));
    vcx.simulate_resize(size(px(1000.), px(720.)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("member-list").is_none());
    click(&mut vcx, "toggle-members");
    assert_eq!(width(&mut vcx), px(344.));
}
