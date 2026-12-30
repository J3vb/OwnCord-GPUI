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

/// The field narrows the list as it is typed and says when nobody is left.
/// Escape brings everybody back, and the next one goes to the message box.
#[gpui::test]
fn the_search_narrows_the_list_until_escape(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    let shown = |vcx: &mut VisualTestContext| {
        ["member-1", "member-2", "member-3"].map(|m| vcx.debug_bounds(m).is_some())
    };
    let title = bounds(&mut vcx, "member-title");
    assert!(title.bottom() <= bounds(&mut vcx, "member-search").top());
    assert_eq!(shown(&mut vcx), [true; 3]);
    click(&mut vcx, "member-search");
    vcx.simulate_input("HER");
    vcx.run_until_parked();
    assert_eq!(shown(&mut vcx), [false, false, true], "heron");
    vcx.simulate_input("zz");
    vcx.run_until_parked();
    assert_eq!(shown(&mut vcx), [false; 3]);
    assert!(vcx.debug_bounds("member-list-empty").is_some());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(shown(&mut vcx), [true; 3]);
    vcx.simulate_input("her");
    vcx.run_until_parked();
    assert_eq!(shown(&mut vcx), [false, false, true], "still in the field");
    vcx.simulate_keystrokes("escape escape");
    vcx.run_until_parked();
    vcx.simulate_input("hi");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "hi");
    assert_eq!(shown(&mut vcx), [true; 3]);
}

/// Who is in a voice channel has a speaker behind their name.
#[gpui::test]
fn a_member_in_voice_has_a_speaker(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let row = |vcx: &mut VisualTestContext| bounds(vcx, "member-3");
    let before = row(&mut vcx);
    let speaker = bounds(&mut vcx, "member-in-voice").center();
    // These three are in the lounge, the others are not.
    let in_lounge = ["member-1", "member-2", "member-3"].map(|n| bounds(&mut vcx, n));
    assert!(in_lounge.iter().any(|r| r.contains(&speaker)));
    // The row keeps its height without a second line, and with one.
    let mut game = PresenceRow::new(UserStatus::Online);
    game.activity = owncord_client::types::GameActivity::new("Chess", 0);
    presence(&models, &mut vcx, 3, game);
    assert_eq!(row(&mut vcx).size, before.size);
    assert!(vcx.debug_bounds("member-group-game").is_some());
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
