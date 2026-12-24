//! The tray icon and the unread count its menu shows.

use gpui::{App, Entity, Subscription, WeakEntity};
use owncord_bridge::spawn_tokio;
use owncord_client::platform::{self as os, SystemTray, TrayMenu, TrayModel, TrayText, TrayUpdate};
use owncord_viewmodel::{ServerList, ViewModels};

use crate::desktop::running;
use crate::desktop::taskbar::{self, push_badge};

/// The tray icon, once a tray host shows it, and whether the host is still
/// there. Only a live tray keeps the app running without a window.
#[derive(Default)]
struct Tray {
    icon: Option<SystemTray>,
    present: bool,
    /// The newest tray-host report, which may come before the icon is kept.
    shown: Option<bool>,
}

impl gpui::Global for Tray {}

/// The tray host shows the icon now, or no longer does.
pub(super) fn note_shown(shown: bool, cx: &mut App) {
    cx.default_global::<Tray>().shown = Some(shown);
}

/// Takes the icon away for good.
pub(super) fn remove(cx: &mut App) {
    cx.set_global(Tray::default());
}

/// Keeps `tray` for the app's lifetime.
pub fn set_tray(tray: SystemTray, cx: &mut App) {
    if running(cx) {
        let shown = cx.try_global::<Tray>().and_then(|t| t.shown);
        cx.set_global(Tray {
            icon: Some(tray),
            present: true,
            shown: Some(shown.unwrap_or(true)),
        });
        // The count may have changed before the icon existed (Linux starts
        // the tray later): show the current one.
        push_menu(cx);
    }
}

/// What the tray shows: the unread count over all signed-in servers,
/// whether there is one, and the words for it.
struct TrayUnread {
    model: TrayModel,
    text: TrayText,
    servers: WeakEntity<ServerList>,
}

impl gpui::Global for TrayUnread {}

/// The unread count the tray shows, and its tooltip, which says it.
pub(super) fn unread(cx: &App) -> Option<(u32, String)> {
    cx.try_global::<TrayUnread>()
        .map(|t| (t.model.unread(), t.model.menu(&t.text).tooltip))
}

/// The badge count (the current client's `unreadBadge.ts`): each signed-in
/// server's mentions plus what its open DMs add, as the user's mutes and
/// levels leave them. Saturates.
pub fn unread_badge(servers: &ServerList) -> u32 {
    servers
        .entries()
        .iter()
        .filter(|e| e.session.is_some())
        .fold(0, |sum: u32, e| {
            sum.saturating_add(e.mentions).saturating_add(e.direct)
        })
}

/// Keeps the tray's and the taskbar's unread count in step with the server
/// list for as long as the returned subscription lives. Call when the tray
/// is started.
pub fn watch_unread(models: &Entity<ViewModels>, text: TrayText, cx: &mut App) -> Subscription {
    let servers = models.read(cx).servers.clone();
    cx.set_global(TrayUnread {
        model: TrayModel::default(),
        text,
        servers: servers.downgrade(),
    });
    taskbar::start(cx);
    cx.observe(&servers, |_, cx| recount(cx))
}

/// Counts the unread again and draws the tray and the badge when it
/// changed. With the unread badge off both show none.
pub fn recount(cx: &mut App) {
    let Some(servers) = cx
        .try_global::<TrayUnread>()
        .and_then(|t| t.servers.upgrade())
    else {
        return;
    };
    let count = if crate::follow::notifications::badge_on(cx) {
        unread_badge(servers.read(cx))
    } else {
        0
    };
    let signed_in = (servers.read(cx).active()).is_some_and(|e| e.session.is_some());
    let model = &mut cx.global_mut::<TrayUnread>().model;
    let (counted, signed) = (model.set_unread(count), model.set_signed_in(signed_in));
    if counted || signed {
        push_menu(cx);
    }
    if counted {
        push_badge(cx);
    }
}

/// The tooltip the tray would show now (tests of the unread count).
#[doc(hidden)]
pub fn tray_tooltip(cx: &App) -> Option<String> {
    cx.try_global::<TrayUnread>()
        .map(|t| t.model.menu(&t.text).tooltip)
}

/// The menu the tray would show now (tests).
#[doc(hidden)]
pub fn tray_menu(cx: &App) -> Option<TrayMenu> {
    cx.try_global::<TrayUnread>().map(|t| t.model.menu(&t.text))
}

/// Draws the current menu on the live icon, if there is one. The OS call
/// never blocks the UI thread.
fn push_menu(cx: &mut App) {
    let Some(menu) = cx.try_global::<TrayUnread>().map(|t| t.model.menu(&t.text)) else {
        return;
    };
    let Some(update) = cx
        .try_global::<Tray>()
        .and_then(|t| t.icon.as_ref())
        .map(|icon| icon.update(&menu))
    else {
        return;
    };
    match update {
        TrayUpdate::Done => {}
        #[cfg(target_os = "linux")]
        TrayUpdate::Later(work) => {
            let task = owncord_bridge::spawn_tokio(cx, work);
            cx.spawn(async move |_| {
                let _ = task.await;
            })
            .detach();
        }
    }
}

/// Acts as if a tray icon were shown, without one (tests of the window
/// rules, D-42).
#[doc(hidden)]
pub fn set_tray_present(cx: &mut App) {
    cx.set_global(Tray {
        icon: None,
        present: true,
        shown: Some(true),
    });
}

/// Whether a tray icon is shown now (D-42).
pub fn tray_live(cx: &App) -> bool {
    cx.try_global::<Tray>()
        .is_some_and(|t| t.present && t.shown == Some(true))
}

/// Shows the tray icon once the runtime runs (design note section 4). The
/// app keeps running without one.
pub(crate) fn start_tray(events: os::PlatformEventSender, cx: &mut App) {
    let menu = os::TrayModel::default().menu(&crate::desktop::tray_words::text());
    let icon = os::TrayIcon {
        width: 32,
        height: 32,
        rgba: TRAY_ICON.to_vec(),
    };
    match os::SystemTray::start(os::APP_ID, os::DISPLAY_NAME, &icon, &menu, events) {
        os::TrayStart::Ready(Some(tray)) => crate::desktop::tray::set_tray(tray, cx),
        os::TrayStart::Ready(None) => {}
        #[cfg(target_os = "linux")]
        os::TrayStart::Later(start) => {
            let started = spawn_tokio(cx, start);
            cx.spawn(async move |cx| {
                if let Ok(Some(tray)) = started.await {
                    cx.update(|cx| crate::desktop::tray::set_tray(tray, cx));
                }
            })
            .detach();
        }
    }
}

/// The current client's icon as RGBA8 (assets/README.md).
const TRAY_ICON: &[u8; 32 * 32 * 4] =
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icon-32.rgba"));
