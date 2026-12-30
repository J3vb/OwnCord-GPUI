//! What Edit profile checks before it sends, and what a failed save leaves.

use super::*;

/// Edge case: the server has a name this client would refuse, such as an
/// older one. It stays, and the rest can be changed.
#[gpui::test]
fn a_name_that_does_not_change_is_not_checked(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    let old = "x".repeat(33);
    own_row_changes(&mut vcx, &models, owl().with_display_name(Some(&old)));
    open_tab(&mut vcx, &models, SettingsTab::Account);
    common::open_editor(&mut vcx);
    click(&mut vcx, "settings-profile-about");
    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input("hoots at noon");
    let problem = vcx.update(|_, cx| view.read(cx).profile(cx).field_problem(cx));
    assert_eq!(problem, None);
    click(&mut vcx, "settings-profile-save");
    let saves = fake.profile_saves.borrow();
    assert_eq!(saves[0].about.as_deref(), Some("hoots at noon"));
    assert_eq!(saves[0].display_name, None);
}

#[gpui::test]
fn a_bad_name_or_a_failed_save_keeps_the_edits_and_says_why(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    own_row_changes(&mut vcx, &models, owl());
    open_tab(&mut vcx, &models, SettingsTab::Account);
    common::open_editor(&mut vcx);

    type_name(&mut vcx, &"x".repeat(33));
    click(&mut vcx, "settings-profile-save");
    assert!(fake.profile_saves.borrow().is_empty(), "no request");
    let problem = vcx.update(|_, cx| view.read(cx).profile(cx).field_problem(cx));
    assert_eq!(problem, Some(owncord_ui::Key::ProfileNameTooLong));

    type_name(&mut vcx, "Owlet");
    *fake.profile_fails.borrow_mut() = Some(ProfileEditError::RateLimited);
    click(&mut vcx, "settings-profile-save");
    assert_eq!(fake.profile_saves.borrow().len(), 1);
    let state = vcx.update(|_, cx| view.read(cx).profile(cx).state);
    assert_eq!(
        state,
        feat_settings::profile::SaveState::Failed(owncord_ui::Key::ProfileRateLimited)
    );
    assert_eq!(name_value(&mut vcx, &view), "Owlet");
    assert!(vcx.update(|_, cx| view.read(cx).profile(cx).dirty(cx)));
    // A server change while editing does not wipe the edits.
    own_row_changes(&mut vcx, &models, owl().with_display_name(Some("Barn Owl")));
    assert_eq!(name_value(&mut vcx, &view), "Owlet");
}
