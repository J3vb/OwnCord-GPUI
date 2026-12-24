//! The member list's search and the rows of people in voice (UI-86).

use owncord_client::types::{DeltaGroup, DeltaKind, PresenceRow, Rev, UserId, UserStatus};

use super::*;

#[path = "member_column.rs"]
mod column;
#[path = "member_keys.rs"]
mod keyboard;

fn presence(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, user: i64, row: PresenceRow) {
    let kind = DeltaKind::PresenceChanged {
        user: UserId::new(user).unwrap(),
        presence: Arc::new(row),
    };
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(2), vec![kind]), cx);
        });
    });
    vcx.run_until_parked();
}

/// The button turns the title into a field that narrows the list as it is
/// typed and says when nobody is left. Escape brings everybody and the title
/// back, and the keys go to the message box.
#[gpui::test]
fn the_search_narrows_the_list_until_escape(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    let shown = |vcx: &mut VisualTestContext| {
        ["member-1", "member-2", "member-3"].map(|m| vcx.debug_bounds(m).is_some())
    };
    let titled = |vcx: &mut VisualTestContext| {
        ["member-title", "member-search"].map(|m| vcx.debug_bounds(m).is_some())
    };
    assert_eq!(shown(&mut vcx), [true; 3]);
    assert_eq!(titled(&mut vcx), [true, false]);
    click(&mut vcx, "member-search-open");
    assert_eq!(titled(&mut vcx), [false, true]);
    vcx.simulate_input("HER");
    vcx.run_until_parked();
    assert_eq!(shown(&mut vcx), [false, false, true], "heron");
    vcx.simulate_input("zz");
    vcx.run_until_parked();
    assert_eq!(shown(&mut vcx), [false; 3]);
    assert!(vcx.debug_bounds("member-list-empty").is_some());
    assert_eq!(titled(&mut vcx), [false, true], "still there");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(shown(&mut vcx), [true; 3]);
    assert_eq!(titled(&mut vcx), [true, false]);
    vcx.simulate_input("hi");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "hi");
}

/// The cross closes a search too. A click elsewhere closes it only while
/// nothing is typed.
#[gpui::test]
fn the_search_closes_with_its_cross_or_when_left_empty(cx: &mut TestAppContext) {
    let (_, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    let open = |vcx: &mut VisualTestContext| vcx.debug_bounds("member-search").is_some();
    vcx.update(|window, _| window.activate_window());
    click(&mut vcx, "member-search-open");
    click(&mut vcx, "composer");
    assert!(!open(&mut vcx), "left empty");
    click(&mut vcx, "member-search-open");
    vcx.simulate_input("her");
    click(&mut vcx, "composer");
    assert!(open(&mut vcx) && vcx.debug_bounds("member-1").is_none());
    click(&mut vcx, "member-search-close");
    assert!(!open(&mut vcx) && vcx.debug_bounds("member-1").is_some());
}

/// Join on a row goes to the room that person is in; there is none on the
/// viewer's own row, for a full room or for somebody in no room.
#[gpui::test]
fn join_on_a_row_goes_to_their_room(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hover(&mut vcx, "member-1");
    assert!(vcx.debug_bounds("member-join").is_none(), "the viewer");
    hover(&mut vcx, "member-4");
    assert!(vcx.debug_bounds("member-join").is_none(), "in no room");
    hover(&mut vcx, "member-3");
    click(&mut vcx, "member-join");
    let joined = VoiceAsk::Join(session(), ch(fixtures::LOUNGE));
    assert_eq!(*sent.voice.borrow(), [joined]);

    let full = (fixtures::channels().iter())
        .map(|c| {
            let mut c = (**c).clone();
            c.voice.max_users = 2;
            Arc::new(c)
        })
        .collect();
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let kind = DeltaKind::ChannelTreeChanged { channels: full };
            m.apply_group(DeltaGroup::new(session(), Rev(3), vec![kind]), cx);
        });
    });
    vcx.run_until_parked();
    hover(&mut vcx, "member-3");
    assert!(vcx.debug_bounds("member-join").is_none(), "full");
}

/// Somebody on the phone app has a phone as status mark, but not once they
/// are offline.
#[gpui::test]
fn the_status_mark_is_a_phone_on_the_phone_app(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(vcx.debug_bounds("phone-mark").is_none());
    let phone = |status| {
        let mut row = PresenceRow::new(status);
        row.mobile = true;
        row
    };
    presence(&models, &mut vcx, 3, phone(UserStatus::Idle));
    assert!(vcx.debug_bounds("phone-mark").is_some());
    presence(&models, &mut vcx, 3, phone(UserStatus::Offline));
    assert!(vcx.debug_bounds("phone-mark").is_none());
}
