//! The settings in a window with no room for the menu beside the page
//! (UI-186): the menu folds into a row, and every control has a place.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use common::{bounds, click, open, open_now, open_tab, press};
use feat_settings::pages::{BUILT, page_settings};
use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext, point, px, size};
use owncord_client::settings::registry::{self, SettingKind};
use owncord_viewmodel::{SettingsTab, ViewModels};

/// The smallest window, and what it has left at a zoom of 200 %.
const SIZES: [(f32, f32); 2] = [(640., 480.), (320., 240.)];

fn named(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

/// The controls of the settings on `tab`, by the names the pages give them:
/// some are hidden in some state, or drawn another way.
fn settings(tab: SettingsTab) -> Vec<&'static str> {
    let mut names = Vec::new();
    for key in page_settings(tab).iter().map(|s| s.key) {
        let short = key.rsplit('.').next().unwrap();
        let ends: Vec<&str> = match registry::find(key).map(|d| &d.kind) {
            Some(SettingKind::Bool) => vec!["on", "off"],
            Some(SettingKind::Choice(ids)) => ids.to_vec(),
            Some(SettingKind::Int { .. } | SettingKind::Level(_)) => vec!["slider", "value"],
            _ => vec![],
        };
        let of = |end: &&str| named(format!("settings-{short}-{end}"));
        names.extend(ends.iter().map(of));
    }
    names
}

/// Other controls of `tab`, which are always there.
fn others(tab: SettingsTab) -> &'static [&'static str] {
    match tab {
        SettingsTab::Account => &[
            "profile-edit-toggle",
            "settings-avatar-change",
            "settings-banner-picture-change",
            "settings-profile-name",
            "settings-profile-about",
            "settings-banner-hex",
            "settings-profile-save",
            "settings-profile-preview",
            "account-two-factor",
            "account-kit",
            "account-password",
            "account-devices",
            "settings-status",
            "account-delete",
        ],
        SettingsTab::PrivacySafety => &["settings-unblock-2", "settings-unblock-77"],
        SettingsTab::MyUploads => &["settings-uploads-newest", "settings-uploads-largest"],
        SettingsTab::Appearance => &[
            "settings-appearance-preview",
            "settings-theme-system",
            "settings-accent-hex",
            "settings-zoom-reset",
        ],
        SettingsTab::VoiceVideo => &[
            "settings-input-device",
            "settings-output-device",
            "settings-camera-device",
            "settings-input_mode-key",
            "settings-noise-strong",
            "settings-sensitivity-off",
            "mic-bar",
            "settings-camera-preview",
            "settings-camera-preview-button",
        ],
        SettingsTab::Notifications => &[
            "settings-sound-style-classic",
            "settings-sound_message",
            "settings-sound_message-play",
        ],
        SettingsTab::Keybinds => &[
            "voice-key-talk-change",
            "voice-key-mute-change",
            "voice-key-deafen-change",
            "voice-key-release",
            "voice-key-reset-all",
        ],
        SettingsTab::Advanced => &["settings-clear-logs", "settings-clear-all"],
        SettingsTab::Logs => &["diag-start", "help-copy", "help-folder", "help-save"],
        SettingsTab::About => &["about-version", "about-licence", "about-notices"],
        SettingsTab::Accessibility => &["settings-large_font-on"],
        SettingsTab::TextImages => &["settings-reset-consent"],
        SettingsTab::StreamerMode => &["settings-streamer_mode-on"],
    }
}

/// Turns the wheel over the page until `name` is in the middle of `view`, or
/// as near as the page goes.
fn scroll_to(vcx: &mut VisualTestContext, name: &'static str, view: Bounds<Pixels>) {
    let dy = view.center().y - bounds(vcx, name).center().y;
    vcx.simulate_event(gpui::ScrollEvent {
        position: view.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), dy)),
        ..Default::default()
    });
    vcx.run_until_parked();
}

/// Everything in `names` that is drawn lies between the sides of `view`, and
/// the wheel brings its lowest and its highest part into it.
fn fits(vcx: &mut VisualTestContext, view: &'static str, names: &[&'static str], what: &str) {
    let view = bounds(vcx, view);
    let mut drawn = Vec::new();
    for name in names {
        let Some(b) = vcx.debug_bounds(name) else {
            continue;
        };
        assert!(
            b.left() >= view.left() && b.right() <= view.right(),
            "{what}: {name} {b:?} in {view:?}"
        );
        drawn.push((b.top(), *name));
    }
    drawn.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    for (_, name) in [drawn.last(), drawn.first()].into_iter().flatten() {
        scroll_to(vcx, name, view);
        let b = bounds(vcx, name);
        assert!(
            b.center().y > view.top() && b.center().y < view.bottom(),
            "{what}: {name} {b:?} in {view:?}"
        );
    }
}

fn open_at(cx: &mut TestAppContext, (w, h): (f32, f32)) -> (VisualTestContext, Entity<ViewModels>) {
    let (_, _, vcx, models) = open(cx);
    vcx.simulate_resize(size(px(w), px(h)));
    vcx.run_until_parked();
    (vcx, models)
}

#[gpui::test]
fn every_control_has_a_place_in_a_small_window(cx: &mut TestAppContext) {
    for at in SIZES {
        let (mut vcx, models) = open_at(cx, at);
        for tab in BUILT.iter().copied() {
            open_tab(&mut vcx, &models, tab);
            assert!(vcx.debug_bounds("settings-menu").is_some(), "{tab:?}");
            if tab == SettingsTab::Account {
                common::open_editor(&mut vcx);
            }
            let mut names = settings(tab);
            for name in others(tab) {
                bounds(&mut vcx, name);
                names.push(name);
            }
            fits(
                &mut vcx,
                "settings-page",
                &names,
                &format!("{tab:?} {at:?}"),
            );
        }
    }
}

/// A row's control stands under its label, and with room beside it; the
/// profile card stays over Edit profile's fields at both sizes.
#[gpui::test]
fn a_row_puts_its_control_under_its_label(cx: &mut TestAppContext) {
    let (mut vcx, models) = open_at(cx, SIZES[0]);
    let under = |vcx: &mut VisualTestContext| {
        open_tab(vcx, &models, SettingsTab::Appearance);
        let date = bounds(vcx, "settings-date_order-auto");
        open_tab(vcx, &models, SettingsTab::Account);
        common::open_editor(vcx);
        let save = bounds(vcx, "settings-profile-save");
        let preview = bounds(vcx, "settings-profile-preview");
        let page = bounds(vcx, "settings-page");
        (date.left() - page.left(), preview.bottom() < save.top())
    };
    let (left, below) = under(&mut vcx);
    assert!(left < px(40.) && below, "{left:?}");
    vcx.simulate_resize(size(px(1280.), px(800.)));
    let (left, below) = under(&mut vcx);
    assert!(left > px(200.) && below, "{left:?}");
    assert!(vcx.debug_bounds("settings-menu").is_none());
}

/// The row opens the list, the keys go through it and pick a page, and
/// Escape folds the list before it closes the settings.
#[gpui::test]
fn the_list_of_pages_works_from_the_keyboard(cx: &mut TestAppContext) {
    for at in SIZES {
        let (mut vcx, models) = open_at(cx, at);
        open_tab(&mut vcx, &models, SettingsTab::Appearance);
        let list = |vcx: &mut VisualTestContext| vcx.debug_bounds("settings-menu-list").is_some();
        // The row is the one stop between the title bar and the page.
        press(&mut vcx, "ctrl-f");
        for _ in 0..8 {
            press(&mut vcx, "tab");
            press(&mut vcx, "enter");
            if list(&mut vcx) || open_now(&mut vcx, &models).is_none() {
                break;
            }
        }
        if !list(&mut vcx) {
            // The X came before it.
            open_tab(&mut vcx, &models, SettingsTab::Appearance);
            click(&mut vcx, "settings-menu");
        }
        assert!(list(&mut vcx), "{at:?}");
        press(&mut vcx, "down");
        press(&mut vcx, "down");
        assert_eq!(
            open_now(&mut vcx, &models),
            Some(SettingsTab::Appearance),
            "the keyboard moved, the page did not"
        );
        press(&mut vcx, "enter");
        assert!(!list(&mut vcx));
        assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::VoiceVideo));
        // The keyboard is on the row again.
        press(&mut vcx, "enter");
        assert!(list(&mut vcx));
        press(&mut vcx, "escape");
        assert!(!list(&mut vcx));
        assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::VoiceVideo));
        press(&mut vcx, "enter");
        assert!(list(&mut vcx));
        press(&mut vcx, "escape");
        press(&mut vcx, "escape");
        assert_eq!(open_now(&mut vcx, &models), None);
    }
}

#[gpui::test]
fn the_list_has_every_page_and_folds_beside_it(cx: &mut TestAppContext) {
    for at in SIZES {
        let (mut vcx, models) = open_at(cx, at);
        open_tab(&mut vcx, &models, SettingsTab::Account);
        click(&mut vcx, "settings-menu");
        let mut names: Vec<_> = (BUILT.iter())
            .map(|t| named(format!("settings-tab-{}", t.id())))
            .collect();
        assert!(names.iter().all(|n| vcx.debug_bounds(n).is_some()));
        names.extend(["settings-edit-profile", "settings-log-out"]);
        fits(&mut vcx, "settings-menu-list", &names, &format!("{at:?}"));
        // Two columns, or one where they do not fit.
        let user = bounds(&mut vcx, names[0]);
        let app = bounds(&mut vcx, "settings-tab-appearance");
        assert_eq!(user.left() == app.left(), at.0 < 480.);
        // The row folds it too.
        let row = bounds(&mut vcx, "settings-menu").center();
        vcx.simulate_click(row, gpui::Modifiers::none());
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("settings-menu-list").is_none());
    }
}

/// Edge case: the page is not left with unsaved edits. The list is folded
/// when the question comes, and the keyboard goes back to its row.
#[gpui::test]
fn a_page_picked_in_the_list_waits_for_unsaved_edits(cx: &mut TestAppContext) {
    for at in SIZES {
        let (mut vcx, models) = open_at(cx, at);
        open_tab(&mut vcx, &models, SettingsTab::Account);
        common::open_editor(&mut vcx);
        let page = bounds(&mut vcx, "settings-page");
        scroll_to(&mut vcx, "settings-banner-6c5fc7", page);
        let swatch = bounds(&mut vcx, "settings-banner-6c5fc7").center();
        vcx.simulate_click(swatch, gpui::Modifiers::none());
        click(&mut vcx, "settings-menu");
        press(&mut vcx, "down");
        press(&mut vcx, "enter");
        let window = bounds(&mut vcx, "settings-window");
        for button in ["settings-unsaved-cancel", "settings-unsaved-confirm"] {
            let b = bounds(&mut vcx, button);
            assert!(
                b.left() >= window.left() && b.right() <= window.right(),
                "{button} {b:?}"
            );
            scroll_to(&mut vcx, button, window);
            assert!(bounds(&mut vcx, button).bottom() <= window.bottom());
        }
        let keep = bounds(&mut vcx, "settings-unsaved-cancel").center();
        vcx.simulate_click(keep, gpui::Modifiers::none());
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("settings-menu-list").is_none());
        assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::Account));
        press(&mut vcx, "enter");
        assert!(vcx.debug_bounds("settings-menu-list").is_some());
    }
}

/// Edge case: the window grows while the list is open, and shrinks again.
#[gpui::test]
fn the_open_list_is_gone_once_the_menu_has_room(cx: &mut TestAppContext) {
    let (mut vcx, models) = open_at(cx, SIZES[0]);
    open_tab(&mut vcx, &models, SettingsTab::Appearance);
    click(&mut vcx, "settings-menu");
    vcx.simulate_resize(size(px(1280.), px(800.)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings-menu-list").is_none());
    vcx.simulate_resize(size(px(640.), px(480.)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings-menu").is_some());
    assert!(vcx.debug_bounds("settings-menu-list").is_none());
}

/// The words in the search field open the list with the pages that match;
/// Enter picks the first. Where the field has no room its icon opens it.
#[gpui::test]
fn the_search_shows_what_it_found_in_the_list(cx: &mut TestAppContext) {
    for at in SIZES {
        let (mut vcx, models) = open_at(cx, at);
        open_tab(&mut vcx, &models, SettingsTab::Account);
        let small = at.0 < 480.;
        assert_eq!(vcx.debug_bounds("settings-search").is_none(), small);
        if small {
            click(&mut vcx, "settings-search-open");
        } else {
            press(&mut vcx, "ctrl-f");
        }
        vcx.simulate_input("licence");
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("settings-tab-about").is_some());
        assert!(vcx.debug_bounds("settings-tab-account").is_none());
        press(&mut vcx, "enter");
        assert!(vcx.debug_bounds("settings-menu-list").is_none());
        assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::About));
        // Emptied, the field goes back into its icon once it is left.
        click(&mut vcx, "settings-search-clear");
        press(&mut vcx, "tab");
        assert_eq!(vcx.debug_bounds("settings-search").is_none(), small);
    }
}

/// The open list goes when another part of the app shows a page: it would
/// cover it, also when that page is the one under it.
#[gpui::test]
fn the_list_does_not_cover_a_page_that_is_asked_for(cx: &mut TestAppContext) {
    let (mut vcx, models) = open_at(cx, SIZES[0]);
    open_tab(&mut vcx, &models, SettingsTab::Account);
    click(&mut vcx, "settings-menu");
    assert!(vcx.debug_bounds("settings-menu-list").is_some());
    open_tab(&mut vcx, &models, SettingsTab::About);
    assert!(vcx.debug_bounds("settings-menu-list").is_none());

    open_tab(&mut vcx, &models, SettingsTab::Account);
    click(&mut vcx, "settings-menu");
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.request_devices();
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings-menu-list").is_none());
}

/// Where the menu only just fits beside the page the voice keys go on a
/// second line, and none of them is cut.
#[gpui::test]
fn the_voice_keys_are_whole_at_every_width(cx: &mut TestAppContext) {
    let (mut vcx, models) = open_at(cx, (1280., 900.));
    open_tab(&mut vcx, &models, SettingsTab::Keybinds);
    let caps = |vcx: &mut VisualTestContext| {
        ["voice-key-mute-change", "voice-key-deafen-change"].map(|cap| bounds(vcx, cap).size.width)
    };
    let whole = caps(&mut vcx);
    for width in (480_u16..=1000).step_by(20) {
        vcx.simulate_resize(size(px(width.into()), px(900.)));
        vcx.run_until_parked();
        assert_eq!(caps(&mut vcx), whole, "{width}");
    }
}
