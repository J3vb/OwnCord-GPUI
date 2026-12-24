//! The keyboard stays in the settings window when a control in it goes away
//! or cannot be used for a moment.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::time::Duration;

use common::{click, open, open_now, open_tab, press};
use gpui::{TestAppContext, VisualTestContext, px, size};
use owncord_client::DmPrivacy;
use owncord_viewmodel::SettingsTab;

fn focus_ids(vcx: &mut VisualTestContext) -> Option<gpui::FocusHandle> {
    vcx.update(|w, cx| w.focused(cx))
}

/// Edge case: the control pressed is disabled while the server answers. The
/// window has the keys meanwhile, and the control has them again after.
#[gpui::test]
fn a_control_that_waits_for_the_server_gets_the_keyboard_back(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    fake.dm_delay.set(Duration::from_secs(1));
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    click(&mut vcx, "settings-allow-member-dms-off");
    assert!(!fake.dm.get().allow_member_dms);
    let waiting = focus_ids(&mut vcx);
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    assert_ne!(focus_ids(&mut vcx), waiting, "the switch has it again");
    press(&mut vcx, "left");
    assert!(fake.dm.get().allow_member_dms, "and takes its keys");

    // Escape works while it waits, too.
    press(&mut vcx, "escape");
    assert_eq!(open_now(&mut vcx, &models), None);
}

/// Edge case: something else took the keyboard while the control waited, and
/// keeps it.
#[gpui::test]
fn a_control_that_waited_does_not_take_the_keyboard_from_a_field(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    fake.dm_delay.set(Duration::from_secs(1));
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    click(&mut vcx, "settings-allow-member-dms-off");
    press(&mut vcx, "ctrl-f");
    let search = focus_ids(&mut vcx);
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    assert_eq!(focus_ids(&mut vcx), search);
    assert_eq!(
        fake.dm.get(),
        DmPrivacy {
            allow_member_dms: false,
            message_requests: true
        }
    );
}

/// A field that closes with its form leaves the keyboard in the window.
#[gpui::test]
fn a_field_that_goes_away_leaves_the_keyboard_in_the_window(cx: &mut TestAppContext) {
    cx.update(|cx| owncord_services::init_themes(std::sync::Arc::default(), cx));
    let (_, _, mut vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1280.), px(1800.)));
    open_tab(&mut vcx, &models, SettingsTab::Appearance);
    click(&mut vcx, "own-theme-new");
    click(&mut vcx, "own-theme-cancel");
    assert!(vcx.debug_bounds("own-theme-cancel").is_none());
    press(&mut vcx, "escape");
    assert_eq!(open_now(&mut vcx, &models), None);
}

/// Edge case: a button of a dialog over the window waits. The dialog keeps
/// the keyboard, so Escape closes it and not the settings.
#[gpui::test]
fn a_dialog_over_the_window_keeps_the_keyboard(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1280.), px(1600.)));
    fake.standing.history_is(
        r#"{"id":8,"kind":"timeout","reason":"","created_at":"2026-12-06 10:00:00",
        "expires_at":"2026-12-06 11:00:00","appealable":true}"#,
    );
    fake.standing.hold();
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    click(&mut vcx, "standing-appeal-8");
    vcx.simulate_input("I was not there");
    // From the text to Cancel and on to Send.
    for key in ["tab", "tab", "enter"] {
        press(&mut vcx, key);
    }
    fake.standing.calls();
    assert!(vcx.debug_bounds("appeal").is_some());
    press(&mut vcx, "escape");
    assert!(vcx.debug_bounds("appeal").is_none());
    assert_eq!(
        open_now(&mut vcx, &models),
        Some(SettingsTab::PrivacySafety)
    );
}
