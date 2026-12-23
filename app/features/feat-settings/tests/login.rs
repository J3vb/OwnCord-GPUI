//! Launch on login and Start minimized on the Advanced page (UI-135).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::time::Duration;

use common::*;
use feat_settings::window::SettingsWindow;
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use owncord_client::settings::{SettingValue, registry};
use owncord_viewmodel::SettingsTab;

fn shown(view: &Entity<SettingsWindow>, vcx: &mut VisualTestContext) -> Option<bool> {
    vcx.read_entity(view, |v, _| v.advanced().launch_at_login())
}

#[gpui::test]
fn the_login_switch_shows_and_changes_what_the_system_has(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Advanced);
    assert_eq!(shown(&view, &mut vcx), Some(false));
    click(&mut vcx, "settings-launch_at_login-on");
    assert_eq!(fake.login.get(), Some(true));
    assert_eq!(shown(&view, &mut vcx), Some(true));

    fake.login_refuses.set(true);
    click(&mut vcx, "settings-launch_at_login-off");
    assert_eq!(shown(&view, &mut vcx), Some(true), "back to what is so");
    assert_eq!(fake.login.get(), Some(true));

    click(&mut vcx, "settings-start_minimized-on");
    assert_eq!(
        fake.store.get(registry::START_MINIMIZED),
        Some(SettingValue::Bool(true))
    );
}

/// The system does not say: no switch that would claim something.
#[gpui::test]
fn without_an_answer_there_is_no_login_row(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    fake.login.set(None);
    open_tab(&mut vcx, &models, SettingsTab::Advanced);
    assert_eq!(shown(&view, &mut vcx), None);
    assert!(vcx.debug_bounds("settings-launch_at_login-on").is_none());
    assert!(vcx.debug_bounds("settings-start_minimized-on").is_some());
}

/// A slow answer: the page shows the pick, and one click counts at a time.
#[gpui::test]
fn a_slow_system_does_not_undo_the_click(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Advanced);
    fake.login_delay.set(Duration::from_secs(1));
    click(&mut vcx, "settings-launch_at_login-on");
    assert_eq!(shown(&view, &mut vcx), Some(true));
    click(&mut vcx, "settings-launch_at_login-off");
    assert_eq!(shown(&view, &mut vcx), Some(true), "still changing");
    vcx.executor().advance_clock(Duration::from_secs(2));
    vcx.run_until_parked();
    assert_eq!(shown(&view, &mut vcx), Some(true));
    click(&mut vcx, "settings-launch_at_login-off");
    assert_eq!(shown(&view, &mut vcx), Some(false));
}
