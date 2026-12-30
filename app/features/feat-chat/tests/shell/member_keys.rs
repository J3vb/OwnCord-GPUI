//! The member list with the keyboard (D-496).

use super::people::{last, someone, watched};
use super::row_keys::{press, tab_to};
use super::*;

fn on_members(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> bool {
    vcx.update(|w, cx| shell.read(cx).rows_with_keyboard(w)) == Some("members")
}

/// The list is one stop for Tab. The arrows go from person to person, Enter
/// opens the profile beside the row and Shift+F10 the menu, whose Escape
/// comes back to the row; what is typed goes to the message box.
#[gpui::test]
fn the_member_list_is_one_stop_for_tab(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    let opened = watched(&mut vcx);
    tab_to(&shell, &mut vcx, "members");
    // The header, then by name: fox, heron, lynx, otter and owl.
    press(&mut vcx, "down down enter");
    let (person, beside) = last(&opened).unwrap();
    assert_eq!(person, someone(3));
    assert_eq!(beside.center().y, bounds(&mut vcx, "member-3").center().y);

    press(&mut vcx, "up shift-f10");
    assert!(last(&opened).is_none());
    press(&mut vcx, "escape");
    assert!(on_members(&shell, &mut vcx), "back on the row");
    press(&mut vcx, "shift-f10 down enter");
    assert_eq!(last(&opened).unwrap().0, someone(2));

    tab_to(&shell, &mut vcx, "members");
    press(&mut vcx, "tab");
    assert!(!on_members(&shell, &mut vcx), "one stop");
    tab_to(&shell, &mut vcx, "members");
    vcx.simulate_input("hi there");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "hi there");
}

/// The list draws the rows in view only: the keys scroll to the others, and
/// go on from a row that was scrolled away with the mouse.
#[gpui::test]
fn the_keys_reach_everybody_of_a_long_list(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let opened = watched(&mut vcx);
    vcx.update(|_, cx| fixtures::crowd(&models, session(), 200, 0, cx));
    vcx.run_until_parked();
    let pressed = |vcx: &mut VisualTestContext, keys: &'static str| {
        press(vcx, keys);
        let (person, beside) = last(&opened).unwrap();
        let list = bounds(vcx, "member-list");
        assert!(list.contains(&beside.center()), "{keys}: {beside:?}");
        person.user.get()
    };
    tab_to(&shell, &mut vcx, "members");
    let first = pressed(&mut vcx, "home down enter");
    let second = pressed(&mut vcx, "down enter");
    let final_one = pressed(&mut vcx, "end enter");
    assert_eq!(pressed(&mut vcx, "down enter"), final_one, "the end");
    let before = pressed(&mut vcx, "up enter");
    assert!(![first, second, final_one].contains(&before));
    let page_up = pressed(&mut vcx, "pageup enter");
    assert!(![before, final_one].contains(&page_up));

    // Scrolled far away with the mouse, the keyboard stays with the list.
    pressed(&mut vcx, "home down enter");
    let at = bounds(&mut vcx, "member-list").center();
    vcx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(-2000.))),
        ..Default::default()
    });
    vcx.run_until_parked();
    assert!(on_members(&shell, &mut vcx));
    assert_eq!(pressed(&mut vcx, "down enter"), second);
}

/// The row with the keyboard leaves the view at the bottom, a little further
/// each time: the keyboard stays with the list at every step.
#[gpui::test]
fn the_keyboard_stays_with_a_list_that_scrolls_away(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| fixtures::crowd(&models, session(), 200, 0, cx));
    vcx.run_until_parked();
    tab_to(&shell, &mut vcx, "members");
    press(&mut vcx, "end");
    let position = bounds(&mut vcx, "member-list").center();
    for step in 0..60 {
        vcx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(1.))),
            ..Default::default()
        });
        vcx.run_until_parked();
        assert!(on_members(&shell, &mut vcx), "{step} px");
    }
}

/// Down in the search goes to the first person it found. When that person
/// leaves the server the keyboard goes to who is in their place.
#[gpui::test]
fn down_in_the_search_goes_to_the_people_found(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let opened = watched(&mut vcx);
    click(&mut vcx, "member-search");
    vcx.simulate_input("o");
    press(&mut vcx, "down down enter");
    let (person, _) = last(&opened).unwrap();
    assert_eq!(person, someone(3), "fox, then heron");

    // The people found leave the server while the keyboard is on them.
    use owncord_client::types::{DeltaGroup, DeltaKind, MemberRow, PresenceRow, Rev};
    let owl = MemberRow::new(someone(1).user, "owl");
    let members = [(Arc::new(owl), Arc::new(PresenceRow::default()))];
    let kinds = vec![DeltaKind::MembersSnapshot {
        members: members.into(),
    }];
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(70), kinds), cx);
        });
    });
    vcx.run_until_parked();
    assert!(on_members(&shell, &mut vcx));
    press(&mut vcx, "enter");
    assert_eq!(last(&opened).unwrap().0, someone(1));
}
