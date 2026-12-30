//! The settings window from the keyboard: the menu, and rows that fold out.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use common::{bounds, click, open, open_now, open_tab, press};
use feat_settings::pages::{self, BUILT};
use gpui::{TestAppContext, VisualTestContext, px, size};
use owncord_viewmodel::SettingsTab;

fn focus(vcx: &mut VisualTestContext) -> Option<gpui::FocusHandle> {
    vcx.update(|w, cx| w.focused(cx))
}

/// From the search field Down goes into the menu, and there the arrow keys,
/// Home and End show the page they go to.
#[gpui::test]
fn the_arrow_keys_go_through_the_menu(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::About);
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("the");
    vcx.run_until_parked();
    let found: Vec<_> = (BUILT.iter().copied())
        .filter(|t| pages::matches(*t, "the"))
        .collect();
    let last = found.len() - 1;
    assert!(last > 1);
    for (key, at) in [
        ("down", 0),
        ("down", 1),
        ("up", 0),
        ("up", 0),
        ("end", last),
        ("down", last),
        ("home", 0),
    ] {
        press(&mut vcx, key);
        assert_eq!(open_now(&mut vcx, &models), Some(found[at]), "{key}");
    }
    // One stop: Tab leaves the menu and Shift+Tab comes back to that page.
    let row = focus(&mut vcx);
    press(&mut vcx, "tab");
    press(&mut vcx, "down");
    assert_eq!(open_now(&mut vcx, &models), Some(found[0]));
    press(&mut vcx, "shift-tab");
    assert_eq!(focus(&mut vcx), row);
}

/// Folded fields with unsaved edits are shown again before the question
/// about them.
#[gpui::test]
fn folded_edits_are_shown_when_leaving_asks(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Account);
    common::open_editor(&mut vcx);
    click(&mut vcx, "settings-banner-6c5fc7");
    click(&mut vcx, "profile-edit-toggle");
    assert!(vcx.debug_bounds("settings-banner-6c5fc7").is_none());
    click(&mut vcx, "settings-tab-appearance");
    click(&mut vcx, "settings-unsaved-cancel");
    bounds(&mut vcx, "settings-banner-6c5fc7");
}

/// Edge case: the page is not left with unsaved edits, so the keyboard stays
/// on it in the menu.
#[gpui::test]
fn the_menu_keeps_its_place_while_edits_wait(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Account);
    common::open_editor(&mut vcx);
    click(&mut vcx, "settings-banner-6c5fc7");
    for key in ["ctrl-f", "down"] {
        press(&mut vcx, key);
    }
    let row = focus(&mut vcx);
    press(&mut vcx, "down");
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::Account));
    click(&mut vcx, "settings-unsaved-cancel");
    assert_eq!(focus(&mut vcx), row);
    press(&mut vcx, "down");
    click(&mut vcx, "settings-unsaved-confirm");
    assert_eq!(
        open_now(&mut vcx, &models),
        Some(SettingsTab::PrivacySafety)
    );
}

#[gpui::test]
fn edit_profile_works_from_the_keyboard(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::About);
    // It stands before the menu.
    for key in ["ctrl-f", "down", "shift-tab", "enter"] {
        press(&mut vcx, key);
    }
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::Account));
}

/// Edge case: the key goes down and up again. A row that folds out is open
/// after that, not open and closed.
#[gpui::test]
fn a_row_folds_out_with_one_press_of_a_key(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1280.), px(2400.)));
    open_tab(&mut vcx, &models, SettingsTab::Logs);
    let shows = |vcx: &mut VisualTestContext| vcx.debug_bounds("logs-view").is_some();
    // The click opens it and puts the focus on it.
    click(&mut vcx, "logs-client");
    assert!(shows(&mut vcx));
    press(&mut vcx, "enter");
    assert!(!shows(&mut vcx));
    press(&mut vcx, "space");
    assert!(shows(&mut vcx));
}
