//! The settings window (UI-15): opening, tabs, search, Escape, device
//! picks and Log out.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use common::{
    Actions, Fake, SOUND_LENGTH, bounds, click, open, open_now, open_on, open_tab, press, reveal,
    session,
};
use feat_settings::advanced::{CONFIRM_SHOWN, Clear, ClearState, RESULT_SHOWN};
use feat_settings::{SettingsWindow, notifications};
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext, px, size};
use owncord_client::graphics::{CardLuid, CardProblem, GraphicsCard};
use owncord_client::notify::Level;
use owncord_client::platform::global_keys::Backend;
use owncord_client::settings::registry;
use owncord_client::sounds::AppSound;
use owncord_client::types::{
    ChannelId, DeltaGroup, DeltaKind, DeviceKind, MemberRow, MicLevel, NotificationLevel,
    PresenceRow, Rev, ServerPolicies, UserId, UserStatus,
};
use owncord_client::{DmPrivacy, PrivacyError, ProfileChanges, ProfileEditError, SettingValue};
use owncord_services::{TrustedServer, TrustedServers};
use owncord_ui::import_card::{ImportCard, ImportServer};
use owncord_viewmodel::{SettingsTab, ViewModels};

#[gpui::test]
fn the_window_opens_on_a_built_page_and_escape_closes_it(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    assert!(vcx.debug_bounds("settings-window").is_none(), "closed");

    // The user bar opens the nav's first tab, Account; every tab has a page
    // and is in the nav.
    open_tab(&mut vcx, &models, SettingsTab::ALL[0]);
    let w = bounds(&mut vcx, "settings-window");
    assert!((f32::from(w.size.width) - (1280. - 2. * 115.2)).abs() < 1.);
    bounds(&mut vcx, "settings-profile-name");
    assert_eq!(feat_settings::pages::BUILT, SettingsTab::ALL);
    open_tab(&mut vcx, &models, SettingsTab::StreamerMode);
    assert!(vcx.debug_bounds("settings-profile-name").is_none());
    bounds(&mut vcx, "settings-tab-streamer-mode");

    click(&mut vcx, "settings-tab-about");
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::About));
    assert!(vcx.debug_bounds("settings-theme-gunmetal").is_none());

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(open_now(&mut vcx, &models), None);
    assert!(vcx.debug_bounds("settings-window").is_none());

    open_tab(&mut vcx, &models, SettingsTab::About);
    click(&mut vcx, "settings-close");
    assert_eq!(open_now(&mut vcx, &models), None);
}

#[gpui::test]
fn the_search_keeps_matching_tabs_only(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    let shown = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).visible_tabs(cx));
    assert_eq!(shown(&mut vcx).len(), feat_settings::pages::BUILT.len());

    click(&mut vcx, "settings-search");
    vcx.simulate_input("headphones");
    vcx.run_until_parked();
    assert_eq!(shown(&mut vcx), vec![SettingsTab::VoiceVideo]);
    assert!(vcx.debug_bounds("settings-tab-about").is_none());

    vcx.simulate_keystrokes("ctrl-a backspace");
    vcx.simulate_input("zzz");
    vcx.run_until_parked();
    assert!(shown(&mut vcx).is_empty());
    bounds(&mut vcx, "settings-no-match");
}

#[gpui::test]
fn a_device_pick_is_saved_and_a_missing_device_says_so(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    let label = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| view.read(cx).device_label(DeviceKind::AudioInput, cx))
    };
    assert_eq!(label(&mut vcx), "System default");

    vcx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.pick_device(DeviceKind::AudioInput, "mic-1", cx)
        });
    });
    assert_eq!(
        fake.store.get(registry::INPUT_DEVICE),
        Some(SettingValue::Text(Arc::from("mic-1")))
    );
    assert_eq!(label(&mut vcx), "Desk mic");

    // A device that was unplugged keeps its pick and says so.
    fake.store
        .set(
            registry::INPUT_DEVICE,
            SettingValue::Text(Arc::from("gone")),
        )
        .unwrap();
    assert_eq!(label(&mut vcx), "gone (not connected)");

    vcx.update(|_, cx| {
        view.update(cx, |v, cx| v.pick_device(DeviceKind::AudioInput, "", cx));
    });
    assert_eq!(label(&mut vcx), "System default");
}

#[gpui::test]
fn log_out_asks_first_and_cancel_keeps_the_session(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::About);

    click(&mut vcx, "settings-log-out");
    bounds(&mut vcx, "settings-log-out-confirm");
    click(&mut vcx, "settings-log-out-cancel");
    assert!(vcx.debug_bounds("settings-log-out-confirm").is_none());
    assert!(fake.log_outs.borrow().is_empty());
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::About));

    click(&mut vcx, "settings-log-out");
    click(&mut vcx, "settings-log-out-confirm");
    assert_eq!(fake.log_outs.borrow().as_slice(), &[session()]);
}

/// Leaving for the sign-in screen closes the window and its open dialog;
/// the focus goes back to what had it before the window opened.
#[gpui::test]
fn closing_drops_the_dialog_and_gives_the_focus_back(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    let before = vcx.update(|w, cx| {
        let h = cx.focus_handle();
        w.focus(&h, cx);
        h
    });
    open_tab(&mut vcx, &models, SettingsTab::About);
    click(&mut vcx, "settings-log-out");
    bounds(&mut vcx, "settings-log-out-confirm");

    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.show_connect();
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings-window").is_none());
    assert!(vcx.update(|w, _| before.is_focused(w)), "focus came back");

    open_tab(&mut vcx, &models, SettingsTab::About);
    assert!(
        vcx.debug_bounds("settings-log-out-confirm").is_none(),
        "the old dialog is gone"
    );
}

#[gpui::test]
fn a_theme_tile_saves_the_theme(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Appearance);
    assert_eq!(vcx.update(|_, cx| view.read(cx).theme_choice()), "gunmetal");
    click(&mut vcx, "settings-theme-light");
    assert_eq!(
        fake.store.get(registry::THEME),
        Some(SettingValue::Text(Arc::from("light")))
    );
    click(&mut vcx, "settings-theme-system");
    assert_eq!(vcx.update(|_, cx| view.read(cx).theme_choice()), "system");
}

/// Accent, text size and density save at once; a hex colour counts once it
/// is whole, and one typed wrong changes nothing.
#[gpui::test]
fn the_appearance_page_saves_at_once(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1600.), px(1300.)));
    open_tab(&mut vcx, &models, SettingsTab::Appearance);
    bounds(&mut vcx, "settings-appearance-preview");
    let text = |key: &str| {
        let value = fake.store.get(key).unwrap();
        value.as_text().unwrap().to_owned()
    };

    click(&mut vcx, "settings-accent-57f287");
    assert_eq!(text(registry::ACCENT), "#57f287");
    vcx.simulate_keystrokes("right");
    assert_eq!(text(registry::ACCENT), "#fee75c", "arrows move the pick");
    click(&mut vcx, "settings-accent-theme");
    assert_eq!(text(registry::ACCENT), "", "the theme's own");

    click(&mut vcx, "settings-accent-hex");
    vcx.simulate_input("#12AB3");
    vcx.run_until_parked();
    assert_eq!(text(registry::ACCENT), "", "not whole yet");
    vcx.simulate_input("4");
    vcx.run_until_parked();
    assert_eq!(text(registry::ACCENT), "#12ab34");
    vcx.simulate_input("x");
    vcx.run_until_parked();
    assert_eq!(text(registry::ACCENT), "#12ab34", "too long, ignored");

    for (name, density) in [
        ("settings-density-log", "log"),
        ("settings-density-compact", "compact"),
        ("settings-density-cosy", "cosy"),
    ] {
        click(&mut vcx, name);
        assert_eq!(text(registry::DENSITY), density);
    }
    vcx.simulate_keystrokes("left");
    assert_eq!(
        text(registry::DENSITY),
        "log",
        "left of the first is the last"
    );

    for (name, key, picked) in [
        ("settings-time_format-12h", registry::TIME_FORMAT, "12h"),
        ("settings-time_format-24h", registry::TIME_FORMAT, "24h"),
        ("settings-time_format-auto", registry::TIME_FORMAT, "auto"),
        ("settings-date_order-mdy", registry::DATE_ORDER, "mdy"),
        ("settings-date_order-dmy", registry::DATE_ORDER, "dmy"),
        ("settings-date_order-ymd", registry::DATE_ORDER, "ymd"),
    ] {
        click(&mut vcx, name);
        assert_eq!(text(key), picked);
    }
    vcx.simulate_keystrokes("right");
    assert_eq!(text(registry::DATE_ORDER), "auto", "round again");

    let b = bounds(&mut vcx, "settings-font_size-slider");
    vcx.simulate_click(
        gpui::point(b.right() - px(1.), b.center().y),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    assert_eq!(
        fake.store.get(registry::FONT_SIZE),
        Some(SettingValue::Int(20))
    );

    // Zoom: the level counts once the thumb is let go, a level set another
    // way moves the thumb, and Reset goes back to 100 %.
    let zoom = || fake.store.get(registry::ZOOM);
    let b = bounds(&mut vcx, "settings-zoom-slider");
    let end = gpui::point(b.right() - px(1.), b.center().y);
    vcx.simulate_mouse_down(end, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(zoom(), Some(SettingValue::Int(100)), "still held");
    vcx.simulate_mouse_up(end, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(zoom(), Some(SettingValue::Int(200)));
    click(&mut vcx, "settings-zoom-reset");
    assert_eq!(zoom(), Some(SettingValue::Int(100)));
    let middle = b.center();
    vcx.simulate_click(middle, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(
        zoom(),
        Some(SettingValue::Int(100)),
        "the thumb is there again"
    );
}

/// The Text & images switches save at once, and Reset asks the app to
/// forget the consent for other sites and says so.
#[gpui::test]
fn the_text_and_images_page_works(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::TextImages);
    for (name, key) in [
        ("settings-link_previews-off", registry::LINK_PREVIEWS),
        ("settings-embeds-off", registry::EMBEDS),
        ("settings-inline_media-off", registry::INLINE_MEDIA),
        ("settings-animate_gifs-off", registry::ANIMATE_GIFS),
        ("settings-animate_emoji-off", registry::ANIMATE_EMOJI),
        ("settings-emoji_button-off", registry::EMOJI_BUTTON),
        ("settings-sticker_button-off", registry::STICKER_BUTTON),
        ("settings-gif_button-off", registry::GIF_BUTTON),
        ("settings-poll_button-off", registry::POLL_BUTTON),
        ("settings-voice_button-off", registry::VOICE_BUTTON),
    ] {
        assert_eq!(fake.store.get(key), Some(SettingValue::Bool(true)));
        click(&mut vcx, name);
        assert_eq!(fake.store.get(key), Some(SettingValue::Bool(false)));
    }
    click(&mut vcx, "settings-send_gifs_at_once-on");
    let at_once = fake.store.get(registry::SEND_GIFS_AT_ONCE);
    assert_eq!(at_once, Some(SettingValue::Bool(true)));
    assert_eq!(fake.resets.get(), 0, "the app resets on its own there");
    click(&mut vcx, "settings-reset-consent");
    assert_eq!(fake.resets.get(), 1);
}

/// Tab reaches the theme tiles, arrows move the pick and Enter picks.
#[gpui::test]
fn the_theme_tiles_work_from_the_keyboard(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Appearance);
    let choice = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).theme_choice());
    // Tab past the search field and the nav tabs to the first tile.
    for _ in 0..=feat_settings::pages::BUILT.len() + 4 {
        vcx.simulate_keystrokes("tab");
        if vcx
            .update(|w, cx| view.read(cx).theme_tile_focused(w))
            .is_some()
        {
            break;
        }
    }
    assert_eq!(
        vcx.update(|w, cx| view.read(cx).theme_tile_focused(w)),
        Some(0)
    );
    vcx.simulate_keystrokes("enter");
    assert_eq!(choice(&mut vcx), "dark");
    vcx.simulate_keystrokes("right");
    assert_eq!(choice(&mut vcx), "neon-glow");
    assert_eq!(
        vcx.update(|w, cx| view.read(cx).theme_tile_focused(w)),
        Some(1)
    );
    vcx.simulate_keystrokes("left left");
    assert_eq!(choice(&mut vcx), "system");
}

fn own_row_changes(vcx: &mut VisualTestContext, models: &Entity<ViewModels>, row: MemberRow) {
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(50),
                    vec![DeltaKind::MemberChanged { row: Arc::new(row) }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
}

fn owl() -> MemberRow {
    let mut row = MemberRow::new(UserId::new(1).unwrap(), "owl").with_display_name(Some("Owl"));
    row.about = Some(Arc::from("hoots at night"));
    row.banner_color = Some(Arc::from("#C0506F"));
    row
}

fn name_value(vcx: &mut VisualTestContext, view: &Entity<SettingsWindow>) -> String {
    vcx.update(|_, cx| view.read(cx).profile(cx).current(cx).display_name)
}

fn type_name(vcx: &mut VisualTestContext, text: &str) {
    click(vcx, "settings-profile-name");
    vcx.simulate_keystrokes("ctrl-a backspace");
    vcx.simulate_input(text);
    vcx.run_until_parked();
}

#[gpui::test]
fn the_profile_starts_from_the_own_row_and_saves_only_what_changed(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    own_row_changes(&mut vcx, &models, owl());
    open_tab(&mut vcx, &models, SettingsTab::Account);
    assert_eq!(name_value(&mut vcx, &view), "Owl");
    let banner = vcx.update(|_, cx| view.read(cx).profile(cx).current(cx).banner_color);
    assert_eq!(
        banner.as_deref(),
        Some("#c0506f"),
        "colours compare lower case"
    );
    bounds(&mut vcx, "settings-profile-preview");

    type_name(&mut vcx, "Night Owl");
    click(&mut vcx, "settings-banner-none");
    click(&mut vcx, "settings-profile-save");
    assert_eq!(
        *fake.profile_saves.borrow(),
        vec![ProfileChanges {
            display_name: Some("Night Owl".into()),
            about: None,
            banner_color: Some(String::new()),
        }]
    );
    bounds(&mut vcx, "settings-profile-status");
    assert!(!vcx.update(|_, cx| view.read(cx).profile(cx).dirty(cx)));

    // The server's echo changes nothing; a later change elsewhere shows.
    own_row_changes(
        &mut vcx,
        &models,
        owl().with_display_name(Some("Night Owl")),
    );
    let mut echoed = owl().with_display_name(Some("Night Owl"));
    echoed.banner_color = None;
    own_row_changes(&mut vcx, &models, echoed);
    assert!(!vcx.update(|_, cx| view.read(cx).profile(cx).dirty(cx)));
    own_row_changes(&mut vcx, &models, owl().with_display_name(Some("Barn Owl")));
    assert_eq!(name_value(&mut vcx, &view), "Barn Owl");
}

#[gpui::test]
fn a_bad_name_or_a_failed_save_keeps_the_edits_and_says_why(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    own_row_changes(&mut vcx, &models, owl());
    open_tab(&mut vcx, &models, SettingsTab::Account);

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

#[gpui::test]
fn leaving_with_unsaved_changes_asks_first(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    own_row_changes(&mut vcx, &models, owl());
    open_tab(&mut vcx, &models, SettingsTab::Account);
    type_name(&mut vcx, "Owlet");

    click(&mut vcx, "settings-tab-about");
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::Account));
    click(&mut vcx, "settings-unsaved-cancel");
    assert_eq!(name_value(&mut vcx, &view), "Owlet", "Keep editing keeps");

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::Account));
    click(&mut vcx, "settings-unsaved-confirm");
    assert_eq!(open_now(&mut vcx, &models), None, "Discard closes");
    assert_eq!(name_value(&mut vcx, &view), "Owl");

    // Nothing changed: no question.
    open_tab(&mut vcx, &models, SettingsTab::Account);
    click(&mut vcx, "settings-tab-about");
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::About));
    click(&mut vcx, "settings-edit-profile");
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::Account));
}

#[gpui::test]
fn the_server_colour_stays_on_offer_and_spaces_alone_change_nothing(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    let mut custom = owl();
    custom.banner_color = Some(Arc::from("#123456"));
    own_row_changes(&mut vcx, &models, custom);
    open_tab(&mut vcx, &models, SettingsTab::Account);
    click(&mut vcx, "settings-banner-none");
    bounds(&mut vcx, "settings-banner-123456");
    click(&mut vcx, "settings-banner-123456");
    let dirty =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).profile(cx).dirty(cx));
    assert!(!dirty(&mut vcx), "back to the server's colour");

    type_name(&mut vcx, " Owl ");
    assert!(!dirty(&mut vcx), "spaces the server trims are no change");
    click(&mut vcx, "settings-profile-save");
    assert!(fake.profile_saves.borrow().is_empty());

    // An empty colour from the server is no colour.
    let mut cleared = owl();
    cleared.banner_color = Some(Arc::from(""));
    own_row_changes(&mut vcx, &models, cleared);
    let banner = vcx.update(|_, cx| view.read(cx).profile(cx).current(cx).banner_color);
    assert_eq!(banner, None);
    assert!(vcx.debug_bounds("settings-banner-").is_none());
    assert!(!dirty(&mut vcx));
}

#[gpui::test]
fn a_change_elsewhere_fills_untouched_fields_and_one_save_runs_at_a_time(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    own_row_changes(&mut vcx, &models, owl());
    open_tab(&mut vcx, &models, SettingsTab::Account);
    type_name(&mut vcx, "Owlet");

    let mut elsewhere = owl();
    elsewhere.about = Some(Arc::from("new about"));
    own_row_changes(&mut vcx, &models, elsewhere);
    let now = vcx.update(|_, cx| view.read(cx).profile(cx).current(cx));
    assert_eq!(now.display_name, "Owlet", "the edit stays");
    assert_eq!(now.about, "new about", "the untouched field follows");

    fake.profile_hold.set(true);
    click(&mut vcx, "settings-profile-save");
    type_name(&mut vcx, "Owlets");
    click(&mut vcx, "settings-profile-save");
    assert_eq!(
        *fake.profile_saves.borrow(),
        vec![ProfileChanges {
            display_name: Some("Owlet".into()),
            ..ProfileChanges::default()
        }],
        "one request; the about from elsewhere is not sent back"
    );
    let state = vcx.update(|_, cx| view.read(cx).profile(cx).state);
    assert_eq!(state, feat_settings::profile::SaveState::Saving);
}

#[gpui::test]
fn a_notification_switch_saves_at_once_and_works_from_the_keyboard(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    let badge = |fake: &Fake| fake.store.get(registry::UNREAD_BADGE);
    assert_eq!(badge(&fake), Some(SettingValue::Bool(true)));

    click(&mut vcx, "settings-unread_badge-off");
    assert_eq!(badge(&fake), Some(SettingValue::Bool(false)));
    vcx.simulate_keystrokes("left");
    vcx.run_until_parked();
    assert_eq!(
        badge(&fake),
        Some(SettingValue::Bool(true)),
        "arrows flip it"
    );
    click(&mut vcx, "settings-desktop-off");
    assert_eq!(
        fake.store.get(registry::DESKTOP_NOTIFICATIONS),
        Some(SettingValue::Bool(false))
    );
    click(&mut vcx, "settings-flash_taskbar-off");
    click(&mut vcx, "settings-suppress_everyone-on");
    assert_eq!(
        fake.store.get(registry::FLASH_TASKBAR),
        Some(SettingValue::Bool(false))
    );
    assert_eq!(
        fake.store.get(registry::SUPPRESS_EVERYONE),
        Some(SettingValue::Bool(true))
    );
}

#[gpui::test]
fn the_permission_row_follows_what_the_system_says(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    assert!(
        vcx.debug_bounds("settings-permission").is_none(),
        "a system without the switch has no row"
    );

    // Blocked in the system's settings while the window stood behind them.
    fake.allowed.set(Some(false));
    vcx.deactivate_window();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings-permission").is_some());
    click(&mut vcx, "settings-permission-allow");
    assert_eq!(fake.system_settings.get(), 1);

    fake.allowed.set(Some(true));
    vcx.deactivate_window();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings-permission").is_some());
    assert!(vcx.debug_bounds("settings-permission-allow").is_none());
}

#[gpui::test]
fn a_sound_tile_switches_its_sound_and_its_arrow_only_plays_it(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    let on = |fake: &Fake| fake.store.get(registry::SOUND_JOIN_LEAVE);

    click(&mut vcx, "settings-sound_join_leave");
    assert_eq!(on(&fake), Some(SettingValue::Bool(false)));
    assert!(fake.played.borrow().is_empty());
    press(&mut vcx, "space");
    assert_eq!(on(&fake), Some(SettingValue::Bool(true)));
    press(&mut vcx, "enter");
    assert_eq!(on(&fake), Some(SettingValue::Bool(false)));
    press(&mut vcx, "enter");

    // Off or not, the arrow plays the tile's sounds one after another.
    click(&mut vcx, "settings-sound_join_leave");
    click(&mut vcx, "settings-sound_join_leave-play");
    assert_eq!(
        on(&fake),
        Some(SettingValue::Bool(false)),
        "the arrow is not the switch"
    );
    assert_eq!(*fake.played.borrow(), vec![AppSound::Join]);
    let step = SOUND_LENGTH + notifications::PREVIEW_GAP;
    vcx.executor().advance_clock(step);
    vcx.run_until_parked();
    assert_eq!(*fake.played.borrow(), vec![AppSound::Join, AppSound::Leave]);

    // Another arrow cuts this one; its own arrow stops it for good.
    click(&mut vcx, "settings-sound_message-play");
    assert_eq!(*fake.stopped.borrow(), vec![2]);
    click(&mut vcx, "settings-sound_message-play");
    assert_eq!(*fake.stopped.borrow(), vec![2, 3]);
    vcx.executor().advance_clock(step * 5);
    vcx.run_until_parked();
    assert_eq!(fake.played.borrow().len(), 3, "nothing goes on in the back");

    // The arrow from the keyboard: one press plays, the next one stops.
    press(&mut vcx, "enter");
    assert_eq!(fake.played.borrow().len(), 4);
    assert_eq!(fake.stopped.borrow().len(), 2);
    press(&mut vcx, "space");
    assert_eq!(fake.played.borrow().len(), 4);
    assert_eq!(fake.stopped.borrow().len(), 3);
}

#[gpui::test]
fn a_preview_ends_with_the_page(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    click(&mut vcx, "settings-sound_mute_deafen-play");
    open_tab(&mut vcx, &models, SettingsTab::About);
    assert_eq!(*fake.stopped.borrow(), vec![1]);

    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    click(&mut vcx, "settings-sound_mute_deafen-play");
    vcx.simulate_keystrokes("escape");
    vcx.executor().advance_clock(Duration::from_secs(10));
    vcx.run_until_parked();
    assert_eq!(*fake.stopped.borrow(), vec![1, 2]);
    assert_eq!(fake.played.borrow().len(), 2);
}

#[gpui::test]
fn volume_and_style_save_at_once_and_the_slider_opens_where_it_was(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    fake.store
        .set(registry::SOUND_VOLUME, SettingValue::Int(20))
        .unwrap();
    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    let volume = |fake: &Fake| fake.store.get(registry::SOUND_VOLUME);
    assert_eq!(
        volume(&fake),
        Some(SettingValue::Int(20)),
        "opening is no change"
    );

    reveal(&mut vcx, "settings-sound-volume");
    let bar = bounds(&mut vcx, "settings-sound-volume");
    vcx.simulate_click(bar.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(volume(&fake), Some(SettingValue::Int(50)));
    assert_eq!(
        *fake.played.borrow(),
        vec![AppSound::Message],
        "letting go plays the new volume"
    );

    click(&mut vcx, "settings-sound-style-classic");
    let style = |fake: &Fake| fake.store.get(registry::SOUND_STYLE);
    assert_eq!(style(&fake), Some(SettingValue::Text("classic".into())));
    vcx.simulate_keystrokes("right");
    vcx.run_until_parked();
    assert_eq!(style(&fake), Some(SettingValue::Text("modern".into())));
}

#[gpui::test]
fn the_dm_switches_save_through_the_server_and_a_refusal_keeps_its_value(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    click(&mut vcx, "settings-message-requests-off");
    assert!(!fake.dm.get().message_requests);

    click(&mut vcx, "settings-allow-member-dms-off");
    assert!(!fake.dm.get().allow_member_dms);
    // Requests cannot change while member DMs are off.
    click(&mut vcx, "settings-message-requests-on");
    assert!(!fake.dm.get().message_requests);

    *fake.privacy_fails.borrow_mut() = Some(PrivacyError::RateLimited);
    click(&mut vcx, "settings-allow-member-dms-on");
    let state = vcx.update(|_, cx| view.read(cx).privacy(cx).clone());
    assert_eq!(
        state.dm,
        feat_settings::privacy::Load::Ready(DmPrivacy {
            allow_member_dms: false,
            message_requests: false,
        })
    );
    assert_eq!(state.dm_problem, Some(owncord_ui::Key::PrivacyRateLimited));
}

#[gpui::test]
fn unblock_removes_the_row_once_the_server_agrees(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    fake.dm_unavailable.set(true);
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    assert!(
        vcx.debug_bounds("settings-allow-member-dms-on").is_none(),
        "a server without the route shows no switches"
    );
    bounds(&mut vcx, "settings-unblock-77");

    *fake.privacy_fails.borrow_mut() = Some(PrivacyError::Failed);
    click(&mut vcx, "settings-unblock-2");
    bounds(&mut vcx, "settings-unblock-2");
    let problem = vcx.update(|_, cx| view.read(cx).privacy(cx).blocks_problem);
    assert_eq!(problem, Some(owncord_ui::Key::PrivacySaveFailed));

    click(&mut vcx, "settings-unblock-2");
    assert!(vcx.debug_bounds("settings-unblock-2").is_none());
    assert_eq!(*fake.blocked.borrow(), vec![UserId::new(77).unwrap()]);
}

/// A blocked person's username stands beside a nickname, and only then; the
/// one who left the server has neither.
#[gpui::test]
fn a_blocked_user_shows_the_username_behind_a_nickname(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    let member = |id: i64, name: &str| MemberRow::new(UserId::new(id).unwrap(), name);
    own_row_changes(
        &mut vcx,
        &models,
        member(2, "red_fox").with_display_name(Some("Red")),
    );
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    let names = vcx.update(|_, cx| view.read(cx).blocked_names(cx));
    assert_eq!(names[0], ("Red".into(), Some("@red_fox".into())));
    assert_eq!(names[1].1, None, "nobody with this id on the server");

    own_row_changes(&mut vcx, &models, member(2, "red_fox"));
    let names = vcx.update(|_, cx| view.read(cx).blocked_names(cx));
    assert_eq!(names[0], ("red_fox".into(), None));
}

/// The settings view is made after the navigator said it was open.
#[gpui::test]
fn opening_on_the_privacy_page_loads_it(cx: &mut TestAppContext) {
    let (view, _, mut vcx, _) = open_on(cx, Some(SettingsTab::PrivacySafety));
    let state = vcx.update(|_, cx| view.read(cx).privacy(cx).clone());
    assert!(
        matches!(state.dm, feat_settings::privacy::Load::Ready(_)),
        "{:?}",
        state.dm
    );
}

#[gpui::test]
fn a_reply_from_an_earlier_visit_is_dropped(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    let first = vcx.update(|_, cx| view.read(cx).privacy(cx).generation);
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    let state = vcx.update(|_, cx| view.read(cx).privacy(cx).clone());
    assert!(state.generation > first, "a reopen is a new load");
    assert!(
        !state.owns(session(), first),
        "the old load's replies no longer fit"
    );
    assert!(state.owns(session(), state.generation));
}

#[gpui::test]
fn the_keybinds_page_lists_bound_keys_and_drops_rows_without_one(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Keybinds);
    click(&mut vcx, "settings-tab-keybinds");
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::Keybinds));
    // Only the settings keys are bound here: Escape closes settings, and
    // the fixed edit key needs no binding. The chat's keys are not bound,
    // so their rows stay out.
    bounds(&mut vcx, "keybind-KeybindsCloseOverlay");
    bounds(&mut vcx, "keybind-KeybindsEditLast");
    assert!(
        vcx.debug_bounds("keybind-KeybindsQuickSwitcher").is_none(),
        "no key, no row"
    );
    assert!(vcx.debug_bounds("keybind-KeybindsNextChannel").is_none());
}

/// The Accessibility switches and the saturation slider save at once; the
/// slider follows a value that changed while the window was closed.
#[gpui::test]
fn accessibility_settings_save_at_once(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    // Tall enough that no row is scrolled out of reach.
    vcx.simulate_resize(size(px(1600.), px(1300.)));
    open_tab(&mut vcx, &models, SettingsTab::Accessibility);
    for (name, key) in [
        ("settings-high_contrast-on", registry::HIGH_CONTRAST),
        ("settings-large_font-on", registry::LARGE_FONT),
        ("settings-underline_links-on", registry::UNDERLINE_LINKS),
        ("settings-reduced_motion-on", registry::REDUCED_MOTION),
    ] {
        click(&mut vcx, name);
        assert_eq!(fake.store.get(key), Some(SettingValue::Bool(true)), "{key}");
    }
    click(&mut vcx, "settings-role_colors-off");
    assert_eq!(
        fake.store.get(registry::ROLE_COLORS),
        Some(SettingValue::Bool(false))
    );

    click(&mut vcx, "settings-saturation-slider");
    let half = fake.store.get(registry::SATURATION).unwrap();
    let half = half.as_int().unwrap();
    assert!((45..=55).contains(&half), "{half}");

    // Changed elsewhere (an import) while the window was closed.
    vcx.simulate_keystrokes("escape");
    fake.store
        .set(registry::SATURATION, SettingValue::Int(100))
        .unwrap();
    open_tab(&mut vcx, &models, SettingsTab::Accessibility);
    vcx.simulate_keystrokes("tab");
    let b = bounds(&mut vcx, "settings-saturation-slider");
    vcx.simulate_click(
        gpui::point(b.right() - px(1.), b.center().y),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    assert_eq!(
        fake.store.get(registry::SATURATION),
        Some(SettingValue::Int(100))
    );
}

/// The row sends a pick for the server on screen and shows what the member
/// list says, also when another device changes it while the page is open.
#[gpui::test]
fn show_me_as_picks_a_status_and_follows_the_member_list(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1280.), px(1600.)));
    open_tab(&mut vcx, &models, SettingsTab::Account);
    let shown = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| view.read(cx).status_shown(cx))
    };
    click(&mut vcx, "settings-status");
    vcx.simulate_keystrokes("down down down enter");
    vcx.run_until_parked();
    assert_eq!(*fake.statuses.borrow(), [(session(), UserStatus::Dnd)]);

    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let kind = DeltaKind::PresenceChanged {
                user: UserId::new(1).unwrap(),
                presence: Arc::new(PresenceRow::new(UserStatus::Invisible)),
            };
            m.apply_group(DeltaGroup::new(session(), Rev(60), vec![kind]), cx);
        });
    });
    assert_eq!(shown(&mut vcx), UserStatus::Invisible);
}

/// The page says how long the server on screen keeps messages, and nothing
/// for a server that did not say.
#[gpui::test]
fn message_retention_shows_once_the_server_said_it(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1280.), px(1600.)));
    open_tab(&mut vcx, &models, SettingsTab::Account);
    bounds(&mut vcx, "settings-retention");
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |list, cx| {
            let key = list.active().unwrap().key.clone();
            assert!(list.set_retention(&key, None));
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings-retention").is_none());
}

/// The call volumes save while the thumb moves, up to 200 %.
#[gpui::test]
fn the_call_volumes_save_at_once(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    for (name, key) in [
        ("settings-input_volume-slider", registry::INPUT_VOLUME),
        ("settings-output_volume-slider", registry::OUTPUT_VOLUME),
    ] {
        let b = bounds(&mut vcx, name);
        for (x, about) in [(b.left() + px(1.), 0..5), (b.right() - px(1.), 195..201)] {
            vcx.simulate_click(gpui::point(x, b.center().y), gpui::Modifiers::none());
            vcx.run_until_parked();
            let percent = fake.store.get(key).and_then(|v| v.as_int()).unwrap();
            assert!(about.contains(&percent), "{key} is {percent}");
        }
    }
}

const SERVER: &str = "chat.example:8443";

fn channel(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

#[gpui::test]
fn the_levels_save_at_once_and_the_server_row_names_what_counts(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    click(&mut vcx, "settings-level-all");
    let global = fake.store.get(registry::NOTIFICATION_LEVEL);
    assert_eq!(global, Some(SettingValue::Text("all".into())));
    let shown = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        let page = view.read_with(vcx, |v, _| v.notifications().clone());
        page.read_with(vcx, |p, cx| p.server_level_shown(cx).unwrap().to_string())
    };
    assert_eq!(shown(&mut vcx), "Follow global setting");

    let mut policies = ServerPolicies::default();
    policies.notification_default = NotificationLevel::Mentions;
    let kind = DeltaKind::PoliciesChanged {
        policies: Arc::new(policies),
    };
    models.update(&mut vcx, |m, cx| {
        m.apply_group(DeltaGroup::new(session(), Rev(9), vec![kind]), cx);
    });
    assert_eq!(shown(&mut vcx), "Use server default (Only @mentions)");
    click(&mut vcx, "settings-level-nothing");
    assert_eq!(shown(&mut vcx), "Follow global setting", "the louder one");

    // The menu: the third entry is "Only @mentions".
    click(&mut vcx, "settings-server-level");
    vcx.simulate_keystrokes("down down down enter");
    assert_eq!(shown(&mut vcx), "Only @mentions");
    click(&mut vcx, "settings-server-level");
    vcx.simulate_keystrokes("down enter");
    assert_eq!(shown(&mut vcx), "Follow global setting");
}

/// Edge cases: a channel that is gone is still listed, and a list that gets
/// shorter under the keyboard keeps the focus.
#[gpui::test]
fn muted_channels_and_overrides_are_listed_with_a_way_back(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    let page = view.read_with(&vcx, |v, _| v.notifications().clone());
    let listed = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        page.read_with(vcx, |p, _| p.listed())
    };
    assert_eq!(listed(&mut vcx), [vec![], vec![]]);

    let levels = models.read_with(&vcx, |m, _| m.notify_levels.clone());
    let hour = Some(Duration::from_secs(3600));
    levels.update(&mut vcx, |l, cx| {
        l.mute(SERVER, channel(1), hour, cx);
        l.mute(SERVER, channel(2), None, cx);
        l.mute(SERVER, channel(900), None, cx);
        l.mute("other.example", channel(1), None, cx);
        l.set_channel_level(SERVER, channel(2), Some(Level::Nothing), cx);
    });
    let [muted, own] = listed(&mut vcx);
    let names: Vec<&str> = muted.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["#general", "#games", "Channel 900"]);
    assert!(muted[0].1.as_ref().unwrap().starts_with("Until "));
    assert_eq!(muted[1].1, None);
    assert_eq!(own, [("#games".to_owned(), Some("Nothing".to_owned()))]);

    // Enter on one button after the other: the focus moves on by itself.
    let focused = |vcx: &mut VisualTestContext| {
        vcx.update(|w, cx| page.read(cx).focused_row(w).map(ChannelId::get))
    };
    for _ in 0..80 {
        if focused(&mut vcx) == Some(2) {
            break;
        }
        vcx.simulate_keystrokes("tab");
        vcx.run_until_parked();
    }
    for next in [Some(900), Some(1), None] {
        press(&mut vcx, "enter");
        assert_eq!(focused(&mut vcx), next);
    }
    assert!(listed(&mut vcx)[0].is_empty());
    click(&mut vcx, "settings-level-reset-2");
    assert_eq!(listed(&mut vcx), [vec![], vec![]]);
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(open_now(&mut vcx, &models), None, "the window has the keys");
}

/// UI-34: Advanced offers the import again, only while the current client
/// has servers; the row comes back after Done.
#[gpui::test]
fn advanced_offers_the_import_only_when_there_is_one(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    let card =
        |vcx: &mut VisualTestContext| vcx.read_entity(&view, |v, _| v.advanced().card().clone());
    open_tab(&mut vcx, &models, SettingsTab::Advanced);
    bounds(&mut vcx, "settings-clear-images");
    assert!(vcx.debug_bounds("settings-import").is_none());
    let find = |vcx: &mut VisualTestContext| {
        click(vcx, "settings-search");
        vcx.simulate_input("import");
        vcx.run_until_parked();
        vcx.update(|_, cx| view.read(cx).visible_tabs(cx))
    };
    assert!(find(&mut vcx).is_empty());
    click(&mut vcx, "settings-close");

    fake.offer.borrow_mut().push(ImportServer {
        key: "home.example".into(),
        name: "Home".into(),
        address: "home.example:8443".into(),
    });
    open_tab(&mut vcx, &models, SettingsTab::Advanced);
    assert_eq!(find(&mut vcx), vec![SettingsTab::Advanced]);
    click(&mut vcx, "settings-import");
    assert_eq!(card(&mut vcx), ImportCard::Offer);
    bounds(&mut vcx, "import-card");
    assert_eq!(fake.imports.get(), 0, "opening the card imports nothing");
    vcx.update(|window, cx| view.update(cx, |v, cx| v.import_now(window, cx)));
    vcx.run_until_parked();
    assert_eq!(fake.imports.get(), 1);
    bounds(&mut vcx, "import-done");
    bounds(&mut vcx, "import-row-home.example");

    // The result does not wait for the next visit.
    click(&mut vcx, "settings-close");
    open_tab(&mut vcx, &models, SettingsTab::Advanced);
    assert_eq!(card(&mut vcx), ImportCard::Hidden);
    bounds(&mut vcx, "settings-import");
}

#[gpui::test]
fn clear_image_cache_runs_once_at_a_time_and_says_how_it_went(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    let state = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&view, |v, _| v.advanced().clear(Clear::Images))
    };
    let wait = |vcx: &mut VisualTestContext, time| {
        vcx.executor().advance_clock(time);
        vcx.run_until_parked();
    };
    open_tab(&mut vcx, &models, SettingsTab::Advanced);
    click(&mut vcx, "settings-clear-images");
    click(&mut vcx, "settings-clear-images");
    assert_eq!(state(&mut vcx), ClearState::Running);
    assert_eq!(fake.clears.get(), 1);
    wait(&mut vcx, std::time::Duration::from_secs(1));
    assert_eq!(state(&mut vcx), ClearState::Cleared);
    wait(&mut vcx, RESULT_SHOWN);
    assert_eq!(state(&mut vcx), ClearState::Ready);

    fake.clear_fails.set(true);
    click(&mut vcx, "settings-clear-images");
    wait(&mut vcx, std::time::Duration::from_secs(1));
    assert_eq!(state(&mut vcx), ClearState::Failed);
}

/// Edge case: one click on Clear & restart clears nothing, and the ask goes
/// away by itself.
#[gpui::test]
fn clear_and_restart_needs_a_second_click(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    let state =
        |vcx: &mut VisualTestContext| vcx.read_entity(&view, |v, _| v.advanced().clear(Clear::All));
    let wait = |vcx: &mut VisualTestContext, time| {
        vcx.executor().advance_clock(time);
        vcx.run_until_parked();
    };
    open_tab(&mut vcx, &models, SettingsTab::Advanced);
    click(&mut vcx, "settings-clear-all");
    assert_eq!(state(&mut vcx), ClearState::Confirm);
    wait(&mut vcx, CONFIRM_SHOWN);
    assert_eq!(state(&mut vcx), ClearState::Ready);
    assert_eq!(fake.all_clears.get(), 0);

    fake.clear_fails.set(true);
    click(&mut vcx, "settings-clear-all");
    click(&mut vcx, "settings-clear-all");
    assert_eq!(fake.all_clears.get(), 1);
    assert_eq!(state(&mut vcx), ClearState::Failed);
    wait(&mut vcx, CONFIRM_SHOWN);
    assert_eq!(state(&mut vcx), ClearState::Ready);

    fake.clear_fails.set(false);
    click(&mut vcx, "settings-clear-all");
    click(&mut vcx, "settings-clear-all");
    assert_eq!(state(&mut vcx), ClearState::Cleared);

    click(&mut vcx, "settings-clear-logs");
    assert_eq!(fake.log_clears.get(), 1);
}

#[gpui::test]
fn the_advanced_switches_save_at_once(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Advanced);
    click(&mut vcx, "settings-developer_mode-on");
    click(&mut vcx, "settings-close_to_tray-off");
    let get = |key| fake.store.get(key);
    assert_eq!(
        get(registry::DEVELOPER_MODE),
        Some(SettingValue::Bool(true))
    );
    assert_eq!(
        get(registry::CLOSE_TO_TRAY),
        Some(SettingValue::Bool(false))
    );
}

/// UI-60: the microphone is watched only while its page shows; the bar is
/// green past the handle while the gate is open.
#[gpui::test]
fn the_level_bar_follows_the_microphone_while_its_page_shows(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    let watchers = || Rc::strong_count(&fake.level) - 1;
    let tick = |vcx: &mut VisualTestContext, ms| {
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        vcx.run_until_parked();
    };
    open_tab(&mut vcx, &models, SettingsTab::About);
    assert_eq!(watchers(), 0);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    assert_eq!(watchers(), 1);

    let level = |level_db, open| {
        Some(MicLevel {
            level_db,
            threshold_db: Some(-40.),
            open,
        })
    };
    fake.level.set(level(-25., true));
    tick(&mut vcx, 60);
    let bar = bounds(&mut vcx, "mic-bar");
    let sent = bounds(&mut vcx, "mic-level-sent");
    let at = |share: f32| f32::from(bar.left() + bar.size.width * share);
    assert!((f32::from(sent.left()) - at(0.5)).abs() < 3., "{sent:?}");
    assert!((f32::from(sent.right()) - at(0.75)).abs() < 3., "{sent:?}");
    fake.level.set(level(-55., false));
    tick(&mut vcx, 1_000);
    assert!(vcx.debug_bounds("mic-level-sent").is_none());
    assert!(vcx.debug_bounds("mic-hint").is_none());
    fake.level.set(None);
    tick(&mut vcx, 1_500);
    assert!(vcx.debug_bounds("mic-level-held").is_none());
    bounds(&mut vcx, "mic-hint");

    open_tab(&mut vcx, &models, SettingsTab::About);
    assert_eq!(watchers(), 0, "the page is gone");
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(watchers(), 0, "the window is closed");
}

/// Push-to-talk takes the place of the sensitivity once its key works; till
/// then the page says why it does not.
#[gpui::test]
fn the_input_mode_shows_what_opens_the_microphone(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    let mode = || fake.store.get(registry::INPUT_MODE);
    let manual = "settings-sensitivity-manual";
    assert!(vcx.debug_bounds(manual).is_some());
    click(&mut vcx, "settings-input_mode-key");
    assert_eq!(
        mode(),
        Some(SettingValue::Text(registry::PUSH_TO_TALK.into()))
    );
    bounds(&mut vcx, "mic-mode-problem");
    assert!(
        vcx.debug_bounds(manual).is_some(),
        "no key: it still counts"
    );
    fake.store
        .set(registry::PUSH_TO_TALK_KEY, SettingValue::Int(5))
        .unwrap();
    let keys = Rc::clone(fake.keys.get().unwrap());
    let backend = |backend, vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            keys.now.update(cx, |n, cx| {
                n.status.backend = backend;
                cx.notify();
            });
        });
        vcx.run_until_parked();
    };
    backend(Backend::Polling, &mut vcx);
    assert!(vcx.debug_bounds("mic-mode-problem").is_none());
    assert!(vcx.debug_bounds(manual).is_none());
    assert!(vcx.debug_bounds("mic-handle").is_none());
    bounds(&mut vcx, "mic-bar");
    backend(Backend::None, &mut vcx);
    bounds(&mut vcx, "mic-mode-problem");
    click(&mut vcx, "settings-input_mode-voice");
    assert_eq!(
        mode(),
        Some(SettingValue::Text(registry::VOICE_ACTIVITY.into()))
    );
    assert!(vcx.debug_bounds("mic-mode-problem").is_none());
}

/// UI-60: the handle sets a manual sensitivity (left sends everything) and
/// is the client's own on automatic; Strong is both noise settings.
#[gpui::test]
fn the_microphone_choices_are_saved(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    let int = |key| fake.store.get(key).and_then(|v| v.as_int());
    let on = |key| fake.store.get(key).and_then(|v| v.as_bool());
    let press = |vcx: &mut VisualTestContext, share: f32| {
        let bar = bounds(vcx, "mic-bar");
        let at = gpui::point(bar.left() + bar.size.width * share, bar.center().y);
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    press(&mut vcx, 0.2);
    assert_eq!(int(registry::SENSITIVITY), Some(50), "automatic");
    click(&mut vcx, "settings-sensitivity-manual");
    assert_eq!(on(registry::AUTO_SENSITIVITY), Some(false));
    press(&mut vcx, 0.2);
    assert_eq!(int(registry::SENSITIVITY), Some(80));
    vcx.simulate_keystrokes("right shift-right");
    assert_eq!(int(registry::SENSITIVITY), Some(69));
    vcx.simulate_keystrokes("home");
    assert_eq!(int(registry::SENSITIVITY), Some(100), "everything is sent");

    let noise = || {
        (
            on(registry::NOISE_SUPPRESSION),
            on(registry::ENHANCED_SUPPRESSION),
        )
    };
    click(&mut vcx, "settings-noise-strong");
    assert_eq!(noise(), (Some(true), Some(true)));
    click(&mut vcx, "settings-noise-off");
    assert_eq!(noise(), (Some(false), Some(false)));
    click(&mut vcx, "settings-echo_cancellation-off");
    assert_eq!(on(registry::ECHO_CANCELLATION), Some(false));
    click(&mut vcx, "settings-auto_gain-off");
    assert_eq!(on(registry::AUTO_GAIN), Some(false));
}

/// UI-73: the camera is on only while its preview shows; it goes off with
/// the page and with the window.
#[gpui::test]
fn the_camera_preview_goes_with_its_page(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    let views = || Rc::strong_count(&fake.camera) - 1;
    let button = "settings-camera-preview-button";
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    assert_eq!(views(), 0, "off until it is asked for");
    click(&mut vcx, button);
    assert_eq!(views(), 1);
    bounds(&mut vcx, "fake-camera");
    click(&mut vcx, button);
    assert_eq!(views(), 0);

    click(&mut vcx, button);
    open_tab(&mut vcx, &models, SettingsTab::About);
    assert_eq!(views(), 0, "the page is gone");
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    assert_eq!(views(), 0, "and it does not come back by itself");
    click(&mut vcx, button);
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(views(), 0, "the window is closed");
}

#[gpui::test]
fn the_camera_choices_are_saved(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    let text = |key| {
        let value = fake.store.get(key)?;
        value.as_text().map(str::to_owned)
    };
    let on = |key| fake.store.get(key).and_then(|v| v.as_bool());
    assert_eq!(on(registry::MIRROR_CAMERA), Some(false));
    click(&mut vcx, "settings-mirror_camera-on");
    assert_eq!(on(registry::MIRROR_CAMERA), Some(true));
    click(&mut vcx, "settings-camera_quality-high");
    assert_eq!(text(registry::CAMERA_QUALITY).as_deref(), Some("high"));
    click(&mut vcx, "settings-auto_play_cameras-off");
    assert_eq!(on(registry::AUTO_PLAY_CAMERAS), Some(false));
    click(&mut vcx, "settings-video_format-h264");
    assert_eq!(text(registry::VIDEO_FORMAT).as_deref(), Some("h264"));
    vcx.update(|_, cx| {
        view.update(cx, |v, cx| v.pick_device(DeviceKind::Camera, "cam-1", cx));
        let label = view.read(cx).device_label(DeviceKind::Camera, cx);
        assert_eq!(label, "Webcam");
    });
}

/// UI-161: what the share picker starts with.
#[gpui::test]
fn the_screen_share_choices_are_saved(cx: &mut TestAppContext) {
    let (_view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    for (key, button, word) in [
        (registry::SHARE_MODE, "settings-share_mode-motion", "motion"),
        (
            registry::SHARE_QUALITY,
            "settings-share_quality-source",
            "source",
        ),
        (registry::SHARE_FPS, "settings-share_fps-60", "60"),
    ] {
        click(&mut vcx, button);
        let value = fake.store.get(key).unwrap();
        assert_eq!(value.as_text(), Some(word));
    }
    let on = |key| fake.store.get(key).and_then(|v| v.as_bool());
    click(&mut vcx, "settings-share_cursor-off");
    click(&mut vcx, "settings-share_copy-on");
    assert_eq!(on(registry::SHARE_CURSOR), Some(false));
    assert_eq!(on(registry::SHARE_COPY), Some(true));
}

/// UI-73: the graphics card shows only where there is a choice (Windows);
/// the page says so when the picked one is not in use.
#[gpui::test]
fn a_graphics_card_is_picked_where_there_is_one(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    let row = "settings-graphics-card";
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    assert!(vcx.debug_bounds(row).is_none());

    let card = |id: &str, name: &str| GraphicsCard {
        id: id.into(),
        name: name.into(),
        luid: CardLuid { high: 0, low: 1 },
    };
    let cards = vec![card("a", "Fast card"), card("b", "Small card")];
    *fake.cards.borrow_mut() = (cards, Some(CardProblem::Missing));
    let gone = SettingValue::Text(Arc::from("gone"));
    fake.store.set(registry::GRAPHICS_CARD, gone).unwrap();
    vcx.simulate_keystrokes("escape");
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    reveal(&mut vcx, row);
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let v = view.read(cx);
            (v.card_label().to_string(), v.card_note())
        })
    };
    assert_eq!(
        state(&mut vcx),
        ("Auto".into(), owncord_ui::Key::GraphicsCardMissing)
    );

    vcx.update(|_, cx| view.update(cx, |v, cx| v.pick_card("b", cx)));
    assert_eq!(
        state(&mut vcx),
        ("Small card".into(), owncord_ui::Key::GraphicsCardDesc)
    );
    let saved = fake.store.get(registry::GRAPHICS_CARD);
    assert_eq!(saved.as_ref().and_then(|v| v.as_text()), Some("b"));
}

#[gpui::test]
fn an_import_from_the_open_window_moves_the_sliders(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Appearance);
    fake.store
        .set(registry::FONT_SIZE, SettingValue::Int(18))
        .unwrap();
    vcx.update(|window, cx| view.update(cx, |v, cx| v.import_now(window, cx)));
    let shown = vcx.update(|_, cx| view.read(cx).slider_value(registry::FONT_SIZE, cx));
    assert_eq!(shown, Some(18));
}

#[gpui::test]
fn unsaved_profile_edits_come_back_after_the_window_closes(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Account);
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| v.pick_banner(Some("#2f6f8f"), window, cx));
    });
    drop(view);
    vcx.update(|window, _| window.remove_window());
    vcx.run_until_parked();
    let actions = Actions(fake);
    let (again, vcx) = cx.add_window_view(|window, cx| {
        SettingsWindow::new(models.clone(), Rc::new(actions), window, cx)
    });
    vcx.run_until_parked();
    let edited = vcx.update(|_, cx| again.read(cx).profile(cx).current(cx));
    assert_eq!(edited.banner_color.as_deref(), Some("#2f6f8f"));
    assert!(vcx.update(|_, cx| again.read(cx).profile(cx).dirty(cx)));
}

/// Before a sign-in the settings show what is the app's own: no page about
/// an account, whichever was open last.
#[gpui::test]
fn signed_out_settings_have_no_account_pages(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Account);
    let tabs = |vcx: &mut VisualTestContext| vcx.read_entity(&view, |v, cx| v.visible_tabs(cx));
    assert!(tabs(&mut vcx).contains(&SettingsTab::Account));
    vcx.update(|_, cx| {
        models.read(cx).servers.clone().update(cx, |s, cx| {
            s.session_ended(common::session());
            cx.notify();
        });
    });
    open_tab(&mut vcx, &models, SettingsTab::Account);
    assert_eq!(tabs(&mut vcx).first(), Some(&SettingsTab::Appearance));
    let shown = vcx.read_entity(&view, |v, cx| v.shown_tab(cx));
    assert_eq!(shown, Some(SettingsTab::Appearance));
    assert!(vcx.debug_bounds("settings-tab-account").is_none());
    assert!(vcx.debug_bounds("settings-tab-appearance").is_some());
}

/// Each trusted site has a Remove, which hands the focus to the site that
/// takes its place, and at last to the section.
#[gpui::test]
fn trusted_sites_can_be_removed(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    let sites = vcx.update(|_, cx| owncord_services::trusted_sites(cx));
    for site in ["c.example", "a.example", "b.example"] {
        sites.trust(site);
    }
    open_tab(&mut vcx, &models, SettingsTab::TextImages);
    let focused =
        |vcx: &mut VisualTestContext| vcx.update(|w, cx| view.read(cx).focused_site(w, cx));
    for _ in 0..80 {
        if focused(&mut vcx).as_deref() == Some("b.example") {
            break;
        }
        vcx.simulate_keystrokes("tab");
        vcx.run_until_parked();
    }
    for next in [Some("c.example"), Some("a.example"), None] {
        press(&mut vcx, "enter");
        assert_eq!(focused(&mut vcx).as_deref(), next);
    }
    assert!(sites.list().is_empty());
    // One trusted while the page shows (a question in a pop-out).
    sites.trust("new.example");
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    bounds(&mut vcx, "trusted-site-new.example");
}

/// Trusted servers with [`owncord_services::trusted_servers`].
struct Certificates(std::cell::RefCell<Vec<TrustedServer>>);

impl TrustedServers for Certificates {
    fn list(&self) -> Vec<TrustedServer> {
        self.0.borrow().clone()
    }

    fn forget(&self, key: &str) {
        self.0.borrow_mut().retain(|s| *s.key != *key);
    }
}

/// A certificate is forgotten only after a yes, and the focus goes on to the
/// next server. Signed out, where one is accepted first, the page is there
/// for as long as something is trusted.
#[gpui::test]
fn a_trusted_certificate_is_forgotten_after_a_yes(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    let server = |key: &str, saved: Option<&str>| TrustedServer {
        key: key.into(),
        saved: saved.map(|name| (name.to_owned(), key.to_owned())),
        fingerprint: vec!["ab"; 32].join(":"),
    };
    let all = Rc::new(Certificates(std::cell::RefCell::new(vec![
        server("chat.example", Some("Friends")),
        server("old.example", None),
    ])));
    vcx.update(|_, cx| owncord_services::init_trusted_servers(all.clone(), cx));
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    for streaming in [true, false] {
        vcx.update(|_, cx| owncord_ui::streamer::set(streaming, cx));
        vcx.run_until_parked();
        for cover in ["server-name-cover", "streamer-cover"] {
            assert_eq!(vcx.debug_bounds(cover).is_some(), streaming, "{cover}");
        }
    }
    click(&mut vcx, "trusted-server-chat.example");
    press(&mut vcx, "escape");
    assert_eq!(all.list().len(), 2, "not without a yes");

    vcx.update(|_, cx| {
        models.read(cx).servers.clone().update(cx, |s, cx| {
            s.session_ended(common::session());
            cx.notify();
        });
    });
    let shown = |vcx: &mut VisualTestContext| vcx.read_entity(&view, |v, cx| v.shown_tab(cx));
    vcx.run_until_parked();
    assert_eq!(shown(&mut vcx), Some(SettingsTab::PrivacySafety));
    let focused =
        |vcx: &mut VisualTestContext| vcx.update(|w, cx| view.read(cx).focused_server(w, cx));
    for _ in 0..80 {
        if focused(&mut vcx).is_some() {
            break;
        }
        press(&mut vcx, "tab");
    }
    assert_eq!(focused(&mut vcx).as_deref(), Some("chat.example"));
    press(&mut vcx, "enter");
    click(&mut vcx, "trusted-server-forget-confirm");
    assert_eq!(all.list(), [server("old.example", None)]);
    assert_eq!(focused(&mut vcx).as_deref(), Some("old.example"));
    click(&mut vcx, "trusted-server-old.example");
    click(&mut vcx, "trusted-server-forget-confirm");
    assert_eq!(shown(&mut vcx), Some(SettingsTab::Appearance));
}
