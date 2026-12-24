//! Platform events on the UI thread (design note
//! `docs/architecture-notes/platform.md` section 3): a deep link or a
//! notification click opens a channel only when the named server is signed
//! in and the channel is in its tree (DL-2).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::rc::Rc;

use std::sync::Arc;

use feat_settings::KeptSecret;
use feat_settings::kept_secret::{SecretKind, keep};
use gpui::{AppContext as _, Entity, TestAppContext};
use owncord_app::alerts;
use owncord_app::platform::{
    JumpTo, MainWindow, ReopenMain, TRAY_WAIT, apply, follow_settings, note_focus_lost,
    set_tray_present, start_hidden, starts_hidden, tray_live, tray_tooltip, unread_badge,
    watch_pending_links, watch_unread, window_closed,
};
use owncord_client::platform::{
    DeepLink, LinkHost, Notice, NoticeTag, NoticeTarget, Notifier, PlatformEvent, TrayCommand,
    TrayText, deep_link,
};
use owncord_client::types::{ChannelId, MessageId, SessionId};
use owncord_viewmodel::{OnConnect, Route, ServerList, TimeZone, ViewModels, fixtures};

fn loaded(cx: &mut TestAppContext) -> (Entity<ViewModels>, SessionId) {
    let session = SessionId::new(1).unwrap();
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session, 5, cx);
        m
    });
    cx.run_until_parked();
    (models, session)
}

fn main_channel(models: &Entity<ViewModels>, cx: &mut TestAppContext) -> Option<ChannelId> {
    cx.update(|cx| models.read(cx).navigator.read(cx).main_channel())
}

fn link(s: &str) -> PlatformEvent {
    PlatformEvent::OpenLink(deep_link::parse(s).unwrap())
}

fn general() -> ChannelId {
    ChannelId::new(fixtures::GENERAL).unwrap()
}

#[gpui::test]
fn a_link_to_a_channel_of_the_signed_in_server_opens_it(cx: &mut TestAppContext) {
    let (models, _) = loaded(cx);
    assert_eq!(main_channel(&models, cx), None);
    cx.update(|cx| {
        apply(
            link("owncord-next://message/1/3?host=chat.example%3A8443"),
            &models,
            cx,
        )
    });
    assert_eq!(main_channel(&models, cx), Some(general()));
}

#[gpui::test]
fn a_link_without_a_host_targets_the_active_server(cx: &mut TestAppContext) {
    let (models, _) = loaded(cx);
    cx.update(|cx| apply(link("owncord-next://channel/1"), &models, cx));
    assert_eq!(main_channel(&models, cx), Some(general()));
}

#[gpui::test]
fn a_link_to_another_server_or_an_unknown_channel_does_not_navigate(cx: &mut TestAppContext) {
    let (models, _) = loaded(cx);
    cx.update(|cx| {
        apply(
            link("owncord-next://channel/1?host=other.example"),
            &models,
            cx,
        );
        apply(link("owncord-next://channel/999999"), &models, cx);
        apply(
            PlatformEvent::OpenLink(DeepLink::Channel {
                channel: general(),
                host: Some(LinkHost::new("user@chat.example:8443").unwrap()),
            }),
            &models,
            cx,
        );
        apply(link("owncord-next://invite/abc"), &models, cx);
    });
    assert_eq!(main_channel(&models, cx), None);
}

#[gpui::test]
fn a_notification_click_for_an_ended_sign_in_is_dropped(cx: &mut TestAppContext) {
    let (models, session) = loaded(cx);
    let click = |session| {
        PlatformEvent::NotificationActivated(NoticeTarget {
            session,
            server: "chat.example:8443".into(),
            channel: general(),
            message: MessageId::new(3),
        })
    };
    cx.update(|cx| apply(click(SessionId::new(2).unwrap()), &models, cx));
    assert_eq!(main_channel(&models, cx), None);
    cx.update(|cx| apply(click(session), &models, cx));
    assert_eq!(main_channel(&models, cx), Some(general()));
}

/// An invite to a server that is signed in to shows that server; any other
/// one goes to the sign-in screen, and nobody is signed out.
#[gpui::test]
fn an_invite_link_goes_to_the_sign_in_screen_unless_already_in(cx: &mut TestAppContext) {
    let (models, session) = loaded(cx);
    let navigator = cx.update(|cx| models.read(cx).navigator.clone());
    cx.update(|cx| {
        apply(
            link(&format!(
                "owncord-next://invite/abc?host=new.example&fp={}",
                "0a".repeat(32)
            )),
            &models,
            cx,
        );
    });
    cx.update(|cx| {
        assert_eq!(navigator.read(cx).main(), Route::Connect);
        assert_eq!(models.read(cx).servers.read(cx).entries().len(), 1);
        let wish = navigator.update(cx, |n, _| n.take_on_connect());
        let Some(OnConnect::Invite(invite)) = wish else {
            panic!("{wish:?}");
        };
        assert_eq!(invite.code.as_str(), "abc");
        assert_eq!(invite.host.unwrap().as_str(), "new.example");
        assert!(invite.cert.is_some());
        apply(
            link("owncord-next://invite/abc?host=chat.example:8443"),
            &models,
            cx,
        );
    });
    cx.update(|cx| {
        assert_eq!(navigator.read(cx).session(), Some(session));
        let wish = navigator.update(cx, |n, _| n.take_on_connect());
        assert_eq!(wish, None);
    });
}

/// The link that started the app arrives before any sign-in: it waits and
/// opens once that server's channels load; a newer link replaces it.
#[gpui::test]
fn a_link_that_starts_the_app_opens_once_the_channels_load(cx: &mut TestAppContext) {
    let session = SessionId::new(1).unwrap();
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let _watch = cx.update(|cx| watch_pending_links(&models, cx));
    cx.update(|cx| {
        apply(link("owncord-next://channel/999999"), &models, cx);
        apply(
            link("owncord-next://channel/1?host=chat.example%3A8443"),
            &models,
            cx,
        );
    });
    assert_eq!(main_channel(&models, cx), None);
    cx.update(|cx| fixtures::load(&models, session, 5, cx));
    cx.run_until_parked();
    assert_eq!(main_channel(&models, cx), Some(general()));
}

fn count_reopens(cx: &mut TestAppContext) -> Rc<std::cell::Cell<u32>> {
    let reopened = Rc::new(std::cell::Cell::new(0));
    let r = Rc::clone(&reopened);
    cx.update(|cx| {
        cx.set_global(MainWindow::default());
        cx.set_global(ReopenMain(Rc::new(move |_| r.set(r.get() + 1))));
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
        MainWindow::opening(cx);
        apply(PlatformEvent::Activate, &models, cx);
    });
    assert_eq!(reopened.get(), 1, "no second window while one opens");
    cx.update(|cx| {
        MainWindow::opened(None, cx);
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
        cx.set_global(MainWindow::default());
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
        cx.set_global(MainWindow::default());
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
        MainWindow::opened(Some(window.into()), cx);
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
        follow_settings(std::sync::Arc::clone(&store), cx);
        cx.set_global(MainWindow::default());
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
        cx.update(|cx| MainWindow::opened(Some(window.into()), cx));
        window
    };
    let window = open(cx);
    cx.update(|cx| {
        follow_settings(store, cx);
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
        MainWindow::opening(cx);
    });
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        MainWindow::opened(Some(window.into()), cx);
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

fn tray_text() -> TrayText {
    TrayText {
        item: |command| format!("{command:?}"),
        status: "Status".into(),
        tooltip: "App".into(),
        tooltip_unread: std::sync::Arc::new(|n| format!("App: {n} unread")),
    }
}

fn session(n: u64) -> SessionId {
    SessionId::new(n).unwrap()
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
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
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
    cx.update(|cx| owncord_app::notifications::follow(std::sync::Arc::clone(&store), cx));
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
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
    use owncord_app::notifications;
    use owncord_client::settings::registry;
    use owncord_client::{SettingValue, SettingsStore};
    use owncord_viewmodel::{NotifyLevels, fixtures};

    let store = std::sync::Arc::new(SettingsStore::new());
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let _watchers = cx.update(|cx| {
        notifications::follow(std::sync::Arc::clone(&store), cx);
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

fn click(session: SessionId, channel: i64, message: Option<i64>) -> PlatformEvent {
    PlatformEvent::NotificationActivated(NoticeTarget {
        session,
        server: "chat.example:8443".into(),
        channel: ChannelId::new(channel).unwrap(),
        message: message.and_then(MessageId::new),
    })
}

type Jumps = Rc<std::cell::RefCell<Vec<(SessionId, ChannelId, MessageId)>>>;

fn record_jumps(cx: &mut TestAppContext) -> Jumps {
    let jumps = Jumps::default();
    let out = Rc::clone(&jumps);
    cx.update(|cx| {
        cx.set_global(JumpTo(Rc::new(move |s, c, m, _| {
            out.borrow_mut().push((s, c, m));
        })));
    });
    jumps
}

/// A click on a notice shows its server, conversation and message, unlike a
/// link: another server is switched to, and a direct message opens.
#[gpui::test]
fn a_notification_click_opens_its_server_and_message(cx: &mut TestAppContext) {
    const DM: i64 = 60;
    let (models, first) = loaded(cx);
    let other = SessionId::new(2).unwrap();
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.servers.update(cx, |s, _| {
                s.signed_in("other.example", "Other", other);
            });
        });
        fixtures::set_dms(&models, other, vec![fixtures::dm(DM, "fox", 2, "")], cx);
        fixtures::set_dms(&models, first, vec![fixtures::dm(DM, "fox", 2, "")], cx);
    });
    cx.run_until_parked();
    let jumps = record_jumps(cx);
    let navigator = cx.update(|cx| models.read(cx).navigator.clone());

    cx.update(|cx| apply(click(first, fixtures::GENERAL, Some(3)), &models, cx));
    assert_eq!(main_channel(&models, cx), Some(general()));
    cx.update(|cx| apply(click(other, DM, Some(7)), &models, cx));
    cx.run_until_parked();
    navigator.read_with(cx, |n, _| assert_eq!(n.session(), Some(other)));
    assert_eq!(main_channel(&models, cx), ChannelId::new(DM));
    cx.update(|cx| apply(click(first, fixtures::GENERAL, None), &models, cx));
    cx.run_until_parked();
    navigator.read_with(cx, |n, _| assert_eq!(n.session(), Some(first)));
    let at = |s, c: i64, m: i64| (s, ChannelId::new(c).unwrap(), MessageId::new(m).unwrap());
    assert_eq!(
        *jumps.borrow(),
        [at(first, fixtures::GENERAL, 3), at(other, DM, 7)]
    );
}

/// The channel already open still jumps to the message, and Settings over it
/// is asked to close.
#[gpui::test]
fn a_notification_click_for_the_open_channel_uncovers_it(cx: &mut TestAppContext) {
    let (models, session) = loaded(cx);
    let jumps = record_jumps(cx);
    let navigator = cx.update(|cx| models.read(cx).navigator.clone());
    cx.update(|cx| {
        apply(click(session, fixtures::GENERAL, None), &models, cx);
        navigator.update(cx, |n, _| {
            n.open_settings(owncord_viewmodel::SettingsTab::Account);
        });
    });
    let window = cx.add_window(|_, _| gpui::Empty);
    cx.update(|cx| {
        MainWindow::opened(Some(window.into()), cx);
        apply(click(session, fixtures::GENERAL, Some(4)), &models, cx);
    });
    assert!(navigator.update(cx, |n, _| n.take_close_request()));
    assert_eq!(jumps.borrow().len(), 1);
    // A chat turned off beside a call comes back.
    navigator.update(cx, |n, _| n.set_chat_hidden(true));
    cx.update(|cx| apply(click(session, fixtures::GENERAL, None), &models, cx));
    let shown = navigator.update(cx, |n, _| n.visible_panes().main_channel);
    assert_eq!(shown, Some(general()));
    // An id the session does not show is not opened.
    cx.update(|cx| apply(click(session, 999, Some(1)), &models, cx));
    assert_eq!(jumps.borrow().len(), 1);
}

/// Another server's notice leaves this server's settings, and what they
/// hold, alone until they closed.
#[gpui::test]
fn a_click_for_another_server_waits_for_settings_to_close(cx: &mut TestAppContext) {
    let (models, first) = loaded(cx);
    let other = SessionId::new(2).unwrap();
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.servers.update(cx, |s, _| {
                s.signed_in("other.example", "Other", other);
            });
        });
        fixtures::set_dms(&models, other, vec![fixtures::dm(60, "fox", 2, "")], cx);
    });
    let navigator = cx.update(|cx| models.read(cx).navigator.clone());
    navigator.update(cx, |n, _| {
        n.open_channel(first, general());
        n.open_settings(owncord_viewmodel::SettingsTab::Account);
    });
    let window = cx.add_window(|_, _| gpui::Empty);
    cx.update(|cx| {
        MainWindow::opened(Some(window.into()), cx);
        apply(click(other, 60, None), &models, cx);
    });
    cx.run_until_parked();
    navigator.read_with(cx, |n, _| assert_eq!(n.session(), Some(first)));
    assert!(navigator.update(cx, |n, _| n.take_close_request()));
    navigator.update(cx, |n, cx| {
        n.close_settings();
        cx.notify();
    });
    cx.run_until_parked();
    navigator.read_with(cx, |n, _| assert_eq!(n.session(), Some(other)));
}

/// A link is followed like a notice: the settings close first, asking as
/// usual. Edge case: they stay open on the sign-in screen, where nothing may
/// open behind them, and a link that leads nowhere leaves them alone.
#[gpui::test]
fn a_link_waits_for_the_settings_to_close(cx: &mut TestAppContext) {
    let (models, session) = loaded(cx);
    let navigator = cx.update(|cx| models.read(cx).navigator.clone());
    let window = cx.add_window(|_, _| gpui::Empty);
    cx.update(|cx| MainWindow::opened(Some(window.into()), cx));
    let settings = |cx: &mut TestAppContext| {
        navigator.update(cx, |n, _| {
            n.open_settings(owncord_viewmodel::SettingsTab::Account);
        });
    };
    let asked = |cx: &mut TestAppContext| navigator.update(cx, |n, _| n.take_close_request());
    let follow = |cx: &mut TestAppContext, to: &str| {
        let event = link(&format!("owncord-next://{to}"));
        cx.update(|cx| apply(event, &models, cx));
        cx.run_until_parked();
    };
    settings(cx);
    follow(cx, "channel/999");
    assert!(!asked(cx));
    follow(cx, "channel/1");
    assert!(asked(cx));
    navigator.read_with(cx, |n, _| assert_eq!(n.session(), Some(session)));

    navigator.update(cx, |n, _| {
        n.show_connect();
    });
    settings(cx);
    follow(cx, "invite/abc?host=new.example");
    assert!(asked(cx));
    let wanted = |cx: &mut TestAppContext| navigator.read_with(cx, |n, _| n.is_wanted_on_connect());
    assert!(!wanted(cx), "the settings are still there");
    navigator.update(cx, |n, cx| {
        n.close_settings();
        cx.notify();
    });
    cx.run_until_parked();
    assert!(wanted(cx));
}

/// A Windows toast launches its link: the token of a live notice makes it a
/// click on that notice, any other link stays a link.
#[gpui::test]
fn a_toast_link_with_a_live_token_counts_as_the_click(cx: &mut TestAppContext) {
    let (models, session) = loaded(cx);
    let jumps = record_jumps(cx);
    let toast = |token: &str| PlatformEvent::NoticeLink {
        token: token.into(),
        link: deep_link::parse("owncord-next://message/1/3?host=other.example").unwrap(),
    };
    let live = NoticeTarget {
        session,
        server: "chat.example:8443".into(),
        channel: general(),
        message: MessageId::new(3),
    };
    cx.update(|cx| alerts::install(Arc::new(Live(live)), cx));
    cx.update(|cx| apply(toast("stale"), &models, cx));
    assert_eq!(main_channel(&models, cx), None, "a link to another server");
    cx.update(|cx| apply(toast("live"), &models, cx));
    assert_eq!(main_channel(&models, cx), Some(general()));
    assert_eq!(jumps.borrow().len(), 1);
}

struct Live(NoticeTarget);

impl Notifier for Live {
    fn clicked(&self, token: &str) -> Option<NoticeTarget> {
        (token == "live").then(|| self.0.clone())
    }
    fn show(&self, _: Notice) {}
    fn withdraw(&self, _: &NoticeTag) {}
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
        MainWindow::opened(Some(window.into()), cx);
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
        follow_settings(store, cx);
        set_tray_present(cx);
        MainWindow::opened(Some(window.into()), cx);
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
