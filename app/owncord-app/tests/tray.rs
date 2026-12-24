//! What the tray's items do, and what the first close to the tray says
//! (UI-144).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::{AppContext as _, Entity, TestAppContext};
use owncord_app::alerts;
use owncord_app::desktop::apply;
use owncord_app::desktop::tray::{set_tray_present, tray_live, tray_menu, watch_unread};
use owncord_app::desktop::tray_words;
use owncord_app::window::main::{MainWindow, read_settings_from, window_closed};
use owncord_client::SettingsStore;
use owncord_client::platform::{
    Notice, NoticeTag, Notifier, PlatformEvent, TrayCommand, TrayEntryKind,
};
use owncord_client::types::{SessionId, UserStatus};
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};

type Sent = Rc<RefCell<Vec<(SessionId, UserStatus)>>>;

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}

fn started(cx: &mut TestAppContext) -> (Entity<ViewModels>, Sent) {
    let sent = Sent::default();
    let out = Rc::clone(&sent);
    let models = cx.update(|cx| {
        let models = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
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
    cx.update(|cx| fixtures::load(&models, session(), 5, cx));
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
        fixtures::load(&models, session(), 5, cx);
        apply(pick(UserStatus::Dnd), &models, cx);
    });
    assert_eq!(*sent.borrow(), [(session(), UserStatus::Dnd)]);
}

/// Counts what the app says; shows it once `up`.
#[derive(Default)]
struct Told {
    up: bool,
    said: Arc<Mutex<Vec<String>>>,
}

impl Notifier for Told {
    fn show(&self, _: Notice) {}
    fn withdraw(&self, _: &NoticeTag) {}
    fn tell(&self, _: &str, body: &str) -> bool {
        if self.up {
            self.said.lock().unwrap().push(body.to_owned());
        }
        self.up
    }
}

/// Opens the main window and closes it with its own button, or through the
/// tray.
fn close(models: &Entity<ViewModels>, from_tray: bool, cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| gpui::Empty);
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| MainWindow::opened(Some(window.into()), cx));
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
    let said = Arc::new(Mutex::new(Vec::new()));
    let notifier = |up| {
        Arc::new(Told {
            up,
            said: Arc::clone(&said),
        })
    };
    cx.update(|cx| {
        read_settings_from(Arc::new(SettingsStore::new()), cx);
        set_tray_present(cx);
        alerts::install(notifier(false), cx);
    });
    close(&models, false, cx);
    assert!(!cx.update(|cx| models.read(cx).layout.read(cx).tray_told()));
    cx.update(|cx| alerts::set_notifier(notifier(true), cx));
    close(&models, true, cx);
    assert!(said.lock().unwrap().is_empty(), "hidden on purpose");
    close(&models, false, cx);
    close(&models, false, cx);
    assert_eq!(
        *said.lock().unwrap(),
        ["OwnCord is still running in the tray"]
    );
    assert!(cx.update(|cx| models.read(cx).layout.read(cx).tray_told()));
}
