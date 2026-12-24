//! What the tray's items do, what the first close to the tray says (UI-144)
//! and the unread count the tray shows.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

#[path = "common/recorder.rs"]
mod recorder;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{Entity, TestAppContext};
use owncord_app::alerts;
use owncord_app::desktop::apply;
use owncord_app::desktop::tray::{
    set_tray_present, tray_live, tray_menu, tray_tooltip, unread_badge, watch_unread,
};
use owncord_app::desktop::tray_words;
use owncord_app::window::main::{opened, read_settings_from, window_closed};
use owncord_client::SettingsStore;
use owncord_client::platform::{PlatformEvent, TrayCommand, TrayEntryKind, TrayText};
use owncord_client::types::{SessionId, UserStatus};
use owncord_viewmodel::{ServerList, ViewModels, fixtures};
use recorder::Recorder;

type Sent = Rc<RefCell<Vec<(SessionId, UserStatus)>>>;

fn session(n: u64) -> SessionId {
    SessionId::new(n).unwrap()
}

fn started(cx: &mut TestAppContext) -> (Entity<ViewModels>, Sent) {
    let sent = Sent::default();
    let out = Rc::clone(&sent);
    let models = cx.update(|cx| {
        let models = fixtures::models(cx);
        let set = move |session, status| out.borrow_mut().push((session, status));
        tray_words::install_with(models.downgrade(), Box::new(set), None, cx);
        watch_unread(&models, tray_words::text(), cx).detach();
        models
    });
    (models, sent)
}

/// The words of the current client's menu, and what needs a server is grey
/// until one is signed in to.
#[gpui::test]
fn the_menu_follows_the_sign_in(cx: &mut TestAppContext) {
    let (models, _) = started(cx);
    let grey = |cx: &mut TestAppContext| -> Vec<String> {
        let items = cx.update(|cx| tray_menu(cx)).unwrap().items;
        let grey = items.into_iter().filter(|i| !i.enabled);
        grey.map(|i| i.label).collect()
    };
    let items = cx.update(|cx| tray_menu(cx)).unwrap().items;
    let labels: Vec<_> = items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Show/Hide",
            "Status",
            "Mute / Unmute",
            "Deafen / Undeafen",
            "Open Log Folder",
            "Quit"
        ]
    );
    let TrayEntryKind::Menu(statuses) = &items[1].kind else {
        panic!("Status opens a menu");
    };
    let labels: Vec<_> = statuses.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["Online", "Idle", "Do Not Disturb", "Invisible"]);
    assert_eq!(grey(cx), ["Status", "Mute / Unmute", "Deafen / Undeafen"]);
    cx.update(|cx| fixtures::load(&models, session(1), 5, cx));
    cx.run_until_parked();
    assert!(grey(cx).is_empty());
}

/// Edge case: a status is picked while the sign-in ends, so the menu that
/// was open still offers it.
#[gpui::test]
fn a_status_goes_to_the_server_that_shows_and_nowhere_without_one(cx: &mut TestAppContext) {
    let (models, sent) = started(cx);
    let pick = |s| PlatformEvent::Tray(TrayCommand::Status(s));
    cx.update(|cx| {
        apply(pick(UserStatus::Idle), &models, cx);
        fixtures::load(&models, session(1), 5, cx);
        apply(pick(UserStatus::Dnd), &models, cx);
    });
    assert_eq!(*sent.borrow(), [(session(1), UserStatus::Dnd)]);
}

/// Opens the main window and closes it with its own button, or through the
/// tray.
fn close(models: &Entity<ViewModels>, from_tray: bool, cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| gpui::Empty);
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| opened(Some(window.into()), cx));
    if from_tray {
        cx.update(|cx| apply(PlatformEvent::Tray(TrayCommand::Open), models, cx));
    } else {
        window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
    }
    cx.run_until_parked();
    cx.update(|cx| window_closed(cx, window.window_id()));
    assert!(cx.update(|cx| tray_live(cx)), "still running");
}

/// Edge case: the desktop cannot show it yet (its notification service
/// starts later), so it is said the next time.
#[gpui::test]
fn the_first_close_to_the_tray_says_so_once(cx: &mut TestAppContext) {
    let (models, _) = started(cx);
    let notifier = |up| {
        Arc::new(Recorder {
            up,
            ..Recorder::default()
        })
    };
    let told = notifier(true);
    cx.update(|cx| {
        read_settings_from(Arc::new(SettingsStore::new()), cx);
        set_tray_present(cx);
        alerts::install(notifier(false), cx);
    });
    close(&models, false, cx);
    assert!(!cx.update(|cx| models.read(cx).layout.read(cx).tray_told()));
    cx.update(|cx| alerts::set_notifier(Arc::clone(&told) as _, cx));
    close(&models, true, cx);
    assert!(told.said.lock().unwrap().is_empty(), "hidden on purpose");
    close(&models, false, cx);
    close(&models, false, cx);
    assert_eq!(
        *told.said.lock().unwrap(),
        ["OwnCord is still running in the tray"]
    );
    assert!(cx.update(|cx| models.read(cx).layout.read(cx).tray_told()));
}

fn tray_text() -> TrayText {
    TrayText {
        item: |command| format!("{command:?}"),
        status: "Status".into(),
        tooltip: "App".into(),
        tooltip_unread: std::sync::Arc::new(|n| format!("App: {n} unread")),
    }
}

/// Mentions and direct messages count; a signed-out server's do not, and
/// the sum saturates.
#[test]
fn the_tray_counts_mentions_of_signed_in_servers_and_saturates() {
    let mut list = ServerList::new();
    assert_eq!(unread_badge(&list), 0);
    list.signed_in("a", "A", session(1));
    list.signed_in("b", "B", session(2));
    list.signed_in("c", "C", session(3));
    list.set_unread(session(1), true, 2);
    list.set_unread(session(2), true, 5);
    list.set_unread(session(3), true, 30);
    list.set_direct(session(3), 10);
    assert_eq!(unread_badge(&list), 47);
    list.session_ended(session(3));
    assert_eq!(unread_badge(&list), 7, "signed out: not counted");
    list.set_unread(session(1), true, u32::MAX);
    assert_eq!(unread_badge(&list), u32::MAX, "saturates");
}

/// The count that changed before any tray icon existed is the one the icon
/// shows when it arrives: the kept model always holds the current count.
#[gpui::test]
fn a_count_that_changed_before_the_icon_exists_is_kept_for_it(cx: &mut TestAppContext) {
    let models = cx.update(fixtures::models);
    let _watch = cx.update(|cx| watch_unread(&models, tray_text(), cx));
    assert_eq!(cx.update(|cx| tray_tooltip(cx)).as_deref(), Some("App"));
    let servers = cx.update(|cx| models.read(cx).servers.clone());
    let set = |mentions, cx: &mut TestAppContext| {
        cx.update(|cx| {
            servers.update(cx, |s, cx| {
                s.signed_in("a", "A", session(1));
                if s.set_unread(session(1), mentions > 0, mentions) {
                    cx.notify();
                }
            });
        });
        cx.run_until_parked();
        cx.update(|cx| tray_tooltip(cx)).unwrap()
    };
    assert_eq!(set(3, cx), "App: 3 unread");
    assert_eq!(set(500, cx), "App: 500 unread");
    assert_eq!(set(0, cx), "App");
}

/// Edge case: the unread badge is switched off while messages wait. The
/// tray clears with the taskbar, and shows the count again when it is
/// switched back on.
#[gpui::test]
fn the_badge_switch_clears_the_tray_too(cx: &mut TestAppContext) {
    use owncord_client::settings::registry;
    use owncord_client::{SettingValue, SettingsStore};

    let store = std::sync::Arc::new(SettingsStore::new());
    cx.update(|cx| owncord_app::follow::notifications::follow(std::sync::Arc::clone(&store), cx))
        .detach();
    let models = cx.update(fixtures::models);
    let _watch = cx.update(|cx| watch_unread(&models, tray_text(), cx));
    cx.update(|cx| {
        models.read(cx).servers.clone().update(cx, |s, cx| {
            s.signed_in("a", "A", session(1));
            s.set_unread(session(1), true, 3);
            cx.notify();
        });
    });
    let shown = |on: bool| {
        store
            .set(registry::UNREAD_BADGE, SettingValue::Bool(on))
            .unwrap();
        cx.run_until_parked();
        cx.update(|cx| tray_tooltip(cx)).unwrap()
    };
    assert_eq!(shown(true), "App: 3 unread");
    assert_eq!(shown(false), "App");
    assert_eq!(shown(true), "App: 3 unread");
}

/// Edge case: the level for every server changes while mentions wait. The
/// server's tab, which feeds the tray and the taskbar, follows at once.
#[gpui::test]
fn the_level_for_every_server_counts_again(cx: &mut TestAppContext) {
    use owncord_app::follow::notifications;
    use owncord_client::settings::registry;
    use owncord_client::{SettingValue, SettingsStore};
    use owncord_viewmodel::NotifyLevels;

    let store = std::sync::Arc::new(SettingsStore::new());
    let models = cx.update(fixtures::models);
    let _watchers = cx.update(|cx| {
        notifications::follow(std::sync::Arc::clone(&store), cx).detach();
        fixtures::load(&models, session(1), 1, cx);
        let levels = models.read(cx).notify_levels.clone();
        levels.update(cx, |l, _| {
            *l = NotifyLevels::new(std::sync::Arc::default(), std::sync::Arc::clone(&store));
        });
        let watchers = (
            notifications::end_mutes(&levels, cx),
            ViewModels::follow_levels(&models, cx),
        );
        fixtures::set_unread(&models, session(1), 1, 3, 2, cx);
        watchers
    });
    let mentions = |level: &str| {
        store
            .set(
                registry::NOTIFICATION_LEVEL,
                SettingValue::Text(level.into()),
            )
            .unwrap();
        cx.run_until_parked();
        cx.update(|cx| models.read(cx).servers.read(cx).entries()[0].mentions)
    };
    assert_eq!(mentions("all"), 2);
    assert_eq!(mentions("nothing"), 0);
    assert_eq!(mentions("mentions"), 2);
}
