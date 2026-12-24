//! The rules of the main window: what closing it does with and without a tray
//! (D-42), a start in the tray (D-361), and what opens it again.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::rc::Rc;

use feat_settings::KeptSecret;
use feat_settings::kept_secret::{SecretKind, keep};
use gpui::{Entity, TestAppContext};
use owncord_app::desktop::apply;
use owncord_app::desktop::tray::{set_tray_present, tray_live};
use owncord_app::window::main::{
    TRAY_WAIT, note_focus_lost, opened, opening, read_settings_from, reopen_with, start_hidden,
    starts_hidden, window_closed,
};
use owncord_client::platform::{PlatformEvent, TrayCommand};
use owncord_client::types::SessionId;
use owncord_viewmodel::{ViewModels, fixtures};

fn loaded(cx: &mut TestAppContext) -> (Entity<ViewModels>, SessionId) {
    let session = SessionId::new(1).unwrap();
    let models = cx.update(|cx| {
        let m = fixtures::models(cx);
        fixtures::load(&m, session, 5, cx);
        m
    });
    cx.run_until_parked();
    (models, session)
}

fn count_reopens(cx: &mut TestAppContext) -> Rc<std::cell::Cell<u32>> {
    let reopened = Rc::new(std::cell::Cell::new(0));
    let r = Rc::clone(&reopened);
    cx.update(|cx| {
        reopen_with(Rc::new(move |_| r.set(r.get() + 1)), cx);
    });
    reopened
}

/// D-42: with the window closed to a live tray, Activate opens it again,
/// once, even while it is still opening; the tray going away with no window
/// opens it too.
#[gpui::test]
fn a_closed_window_comes_back_on_activate_and_when_the_tray_goes(cx: &mut TestAppContext) {
    let (models, _) = loaded(cx);
    let reopened = count_reopens(cx);
    cx.update(|cx| {
        set_tray_present(cx);
        apply(PlatformEvent::Activate, &models, cx);
    });
    assert_eq!(reopened.get(), 1);
    cx.update(|cx| {
        opening(cx);
        apply(PlatformEvent::Activate, &models, cx);
    });
    assert_eq!(reopened.get(), 1, "no second window while one opens");
    cx.update(|cx| {
        opened(None, cx);
        apply(PlatformEvent::TrayShown(true), &models, cx);
    });
    assert_eq!(reopened.get(), 1, "the tray coming back opens nothing");
    cx.update(|cx| apply(PlatformEvent::TrayShown(false), &models, cx));
    assert_eq!(reopened.get(), 2, "no tray and no window: open one");
    assert!(!cx.update(|cx| tray_live(cx)));
}

/// D-361: started at login into the tray. The tray that comes up late still
/// gets its app; a desktop without one gets the window after a while.
#[gpui::test]
fn a_start_in_the_tray_opens_the_window_only_without_a_tray(cx: &mut TestAppContext) {
    let (models, _) = loaded(cx);
    let reopened = count_reopens(cx);
    let wait = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(TRAY_WAIT);
        cx.run_until_parked();
    };
    cx.update(|cx| {
        start_hidden(cx);
        apply(PlatformEvent::TrayShown(false), &models, cx);
    });
    assert_eq!(reopened.get(), 0, "the tray may still come up");
    cx.update(set_tray_present);
    wait(cx);
    assert_eq!(reopened.get(), 0);
    cx.update(|cx| apply(PlatformEvent::Tray(TrayCommand::Open), &models, cx));
    assert_eq!(reopened.get(), 1);

    cx.update(|cx| {
        start_hidden(cx);
        apply(PlatformEvent::TrayShown(false), &models, cx);
    });
    wait(cx);
    assert_eq!(reopened.get(), 2, "no tray: the window opens after all");
}

/// Only the system's start, and only when the user asked for it.
#[test]
fn a_start_is_hidden_only_at_login_with_the_setting_on() {
    let store = owncord_client::SettingsStore::new();
    assert!(!starts_hidden(true, &store), "off at first");
    store
        .set(
            owncord_client::settings::registry::START_MINIMIZED,
            owncord_client::SettingValue::Bool(true),
        )
        .unwrap();
    assert!(starts_hidden(true, &store));
    assert!(!starts_hidden(false, &store), "the user opened it");
}

/// Closing the main window keeps the app while a tray shows the icon.
#[gpui::test]
fn closing_the_window_to_a_live_tray_keeps_the_app(cx: &mut TestAppContext) {
    let (models, _) = loaded(cx);
    let reopened = count_reopens(cx);
    let window = cx.add_window(|_, _| gpui::Empty);
    let id = window.window_id();
    cx.update(|cx| {
        opened(Some(window.into()), cx);
        set_tray_present(cx);
    });
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        window_closed(cx, id);
        assert!(tray_live(cx), "not quitting: quit would drop the tray");
        apply(PlatformEvent::Activate, &models, cx);
    });
    assert_eq!(reopened.get(), 1);
}

/// With Close to tray off, closing the last window quits, tray or not.
#[gpui::test]
fn closing_the_window_quits_when_close_to_tray_is_off(cx: &mut TestAppContext) {
    let store = std::sync::Arc::new(owncord_client::SettingsStore::new());
    cx.update(|cx| {
        read_settings_from(std::sync::Arc::clone(&store), cx);
        set_tray_present(cx);
    });
    let window = cx.add_window(|_, _| gpui::Empty);
    let id = window.window_id();
    store
        .set(
            owncord_client::settings::registry::CLOSE_TO_TRAY,
            owncord_client::SettingValue::Bool(false),
        )
        .unwrap();
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        window_closed(cx, id);
    });
    cx.update(|cx| assert!(!tray_live(cx), "quitting drops the tray first"));
}

/// The tray's Show/Hide keeps the app with Close to tray off, and the next
/// plain close quits again.
#[gpui::test]
fn hiding_from_the_tray_keeps_the_app_when_close_to_tray_is_off(cx: &mut TestAppContext) {
    use owncord_client::platform::TrayCommand;
    let (models, _) = loaded(cx);
    let reopened = count_reopens(cx);
    let store = std::sync::Arc::new(owncord_client::SettingsStore::new());
    store
        .set(
            owncord_client::settings::registry::CLOSE_TO_TRAY,
            owncord_client::SettingValue::Bool(false),
        )
        .unwrap();
    let open = |cx: &mut TestAppContext| {
        let window = cx.add_window(|_, _| gpui::Empty);
        window
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        cx.update(|cx| opened(Some(window.into()), cx));
        window
    };
    let window = open(cx);
    cx.update(|cx| {
        read_settings_from(store, cx);
        set_tray_present(cx);
        apply(PlatformEvent::Tray(TrayCommand::Open), &models, cx);
    });
    cx.run_until_parked();
    cx.update(|cx| {
        window_closed(cx, window.window_id());
    });
    cx.update(|cx| {
        assert!(tray_live(cx), "hidden on purpose: still running");
        apply(PlatformEvent::Tray(TrayCommand::Open), &models, cx);
    });
    assert_eq!(reopened.get(), 1);

    let window = open(cx);
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        window_closed(cx, window.window_id());
    });
    cx.update(|cx| assert!(!tray_live(cx), "a plain close quits"));
}

/// A window closed before its opening finished is not kept as the main
/// window, so Activate opens a new one instead of touching the dead one.
#[gpui::test]
fn a_window_closed_while_opening_is_not_kept(cx: &mut TestAppContext) {
    let (models, _) = loaded(cx);
    let reopened = count_reopens(cx);
    let window = cx.add_window(|_, _| gpui::Empty);
    cx.update(|cx| {
        set_tray_present(cx);
        opening(cx);
    });
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        opened(Some(window.into()), cx);
        apply(PlatformEvent::Activate, &models, cx);
    });
    assert_eq!(reopened.get(), 1);
}

/// A new recovery kit that nobody saved yet: Quit opens the window with it
/// and keeps the tray; the next Quit goes through.
#[gpui::test]
fn quit_shows_a_kept_secret_first(cx: &mut TestAppContext) {
    let (models, _) = loaded(cx);
    let reopened = count_reopens(cx);
    let quit = || PlatformEvent::Tray(TrayCommand::Quit);
    cx.update(|cx| {
        let _shelf = KeptSecret::install(cx);
        set_tray_present(cx);
        keep(SecretKind::Kit, "nora".into(), "kit".into(), cx);
        apply(quit(), &models, cx);
        assert!(tray_live(cx), "not quitting");
        assert_eq!(reopened.get(), 1);
        apply(quit(), &models, cx);
        assert!(!tray_live(cx), "asked once");
    });
    assert_eq!(reopened.get(), 1);
}

/// Closing the window with a new recovery secret not yet saved brings it
/// forward instead of quitting.
#[gpui::test]
fn closing_the_window_shows_a_kept_secret_first(cx: &mut TestAppContext) {
    let reopened = count_reopens(cx);
    let window = cx.add_window(|_, _| gpui::Empty);
    let id = window.window_id();
    cx.update(|cx| {
        let _shelf = KeptSecret::install(cx);
        opened(Some(window.into()), cx);
        keep(SecretKind::Kit, "nora".into(), "kit".into(), cx);
    });
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| window_closed(cx, id));
    cx.run_until_parked();
    assert_eq!(reopened.get(), 1, "the window comes back with the secret");
}

/// Clicking the tray takes the focus first, so a window that lost it a
/// moment ago still hides, and one left long ago comes forward.
#[gpui::test]
fn show_hide_from_the_tray_counts_a_window_just_left(cx: &mut TestAppContext) {
    let (models, _) = loaded(cx);
    let store = std::sync::Arc::new(owncord_client::SettingsStore::new());
    let window = cx.add_window(|_, _| gpui::Empty);
    cx.update(|cx| {
        read_settings_from(store, cx);
        set_tray_present(cx);
        opened(Some(window.into()), cx);
        note_focus_lost(cx);
    });
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    cx.update(|cx| apply(PlatformEvent::Tray(TrayCommand::Open), &models, cx));
    cx.run_until_parked();
    assert!(window.update(cx, |_, _, _| {}).is_ok(), "brought forward");
    cx.update(note_focus_lost);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.update(|cx| apply(PlatformEvent::Tray(TrayCommand::Open), &models, cx));
    cx.run_until_parked();
    assert!(window.update(cx, |_, _, _| {}).is_err(), "hidden");
}
