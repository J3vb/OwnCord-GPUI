//! Platform events on the UI thread (design note
//! `docs/architecture-notes/platform.md` sections 1-3): later launches,
//! deep links, and (with their adapters) tray and notification clicks.
//! Only this module turns them into window and `Navigator` changes.

use std::time::{Duration, Instant};

use std::rc::Rc;
use std::sync::Arc;

use gpui::{AnyWindowHandle, App, Entity, Subscription, Task, WeakEntity, WindowId};
use owncord_bridge::{Quit, QuitPhase};
use owncord_client::platform::NoticeTarget;
use owncord_client::platform::deep_link::InviteInput;
use owncord_client::platform::{
    APP_ID, BadgeUpdate, DeepLink, InstanceServer, NativeWindow, PlatformEvent, PlatformEvents,
    SystemTray, TaskbarBadge, TrayCommand, TrayMenu, TrayModel, TrayText, TrayUpdate,
    server_key_for,
};
use owncord_client::settings::registry;
use owncord_client::types::{ChannelId, MessageId, SessionId};
use owncord_client::{SettingGroup, SettingsStore};
use owncord_viewmodel::{Navigator, ServerList, ViewModels};

/// The main window, once open, and whether one is being opened (so a
/// launch or click meanwhile does not open a second).
#[derive(Default)]
pub struct MainWindow {
    handle: Option<AnyWindowHandle>,
    opening: bool,
}

impl MainWindow {
    /// A main window is being opened.
    pub fn opening(cx: &mut App) {
        cx.global_mut::<Self>().opening = true;
    }

    /// The main window opened as `handle`, or failed to (`None`). A
    /// window closed before this runs counts as not open. With no window
    /// left the app quits, unless it stays in the tray.
    pub fn opened(handle: Option<AnyWindowHandle>, cx: &mut App) {
        let handle = handle.filter(|h| cx.windows().iter().any(|w| w.window_id() == h.window_id()));
        cx.set_global(Self {
            handle,
            opening: false,
        });
        if handle.is_some() {
            cx.set_global(HiddenToTray(false));
            push_badge(cx);
        }
        if handle.is_none() && cx.windows().is_empty() && !stays_in_tray(cx) {
            quit(cx);
        }
    }
}

impl gpui::Global for MainWindow {}

/// Asks the OS to draw attention to the main window (a flashing taskbar
/// button), until it is activated. Nothing happens while it is active, or
/// closed to the tray.
pub fn flash(cx: &mut App) {
    let window = cx.try_global::<MainWindow>().and_then(|w| w.handle);
    if let Some(window) = window {
        window
            .update(cx, |_, window, _| window.request_attention())
            .ok();
    }
}

/// How long after losing the focus the main window still counts as the one
/// the user is in: clicking the tray icon or opening its menu takes it.
const IN_USE_GRACE: Duration = Duration::from_secs(2);

/// When the main window last lost the focus.
struct FocusLost(Instant);

impl gpui::Global for FocusLost {}

/// Notes when `window`, the main one, loses the focus.
pub fn watch_focus(window: &mut gpui::Window, cx: &mut gpui::Context<crate::shell::AppShell>) {
    owncord_services::set_pictures_in_view(window.is_visible(), cx);
    cx.observe_window_visibility(window, |_, visibility, _, cx| {
        owncord_services::set_pictures_in_view(visibility.is_visible(), cx);
    })
    .detach();
    cx.observe_window_activation(window, |_, window, cx| {
        if !window.is_window_active() {
            note_focus_lost(cx);
        }
    })
    .detach();
}

/// The main window lost the focus now.
#[doc(hidden)]
pub fn note_focus_lost(cx: &mut App) {
    let now = cx.background_executor().now();
    cx.set_global(FocusLost(now));
}

/// Whether the user is in `window`, or was a moment ago.
fn in_use(window: AnyWindowHandle, cx: &mut App) -> bool {
    let active = window
        .update(cx, |_, window, _| window.is_window_active())
        .unwrap_or(false);
    let now = cx.background_executor().now();
    active
        || cx
            .try_global::<FocusLost>()
            .is_some_and(|lost| now.saturating_duration_since(lost.0) < IN_USE_GRACE)
}

/// Opens the main window again (after close-to-tray, D-42).
pub struct ReopenMain(pub Rc<dyn Fn(&mut App)>);

impl gpui::Global for ReopenMain {}

/// What [`JumpTo`] calls.
pub type Jump = Rc<dyn Fn(SessionId, ChannelId, MessageId, &mut App)>;

/// Scrolls a conversation to a message (a notice click or a message link).
pub struct JumpTo(pub Jump);

impl gpui::Global for JumpTo {}

/// The tray icon, once a tray host shows it, and whether the host is still
/// there. Only a live tray keeps the app running without a window.
#[derive(Default)]
pub struct Tray {
    icon: Option<SystemTray>,
    present: bool,
    /// The newest tray-host report, which may come before the icon is kept.
    shown: Option<bool>,
}

impl gpui::Global for Tray {}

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
    cx.set_global(Taskbar(TaskbarBadge::new(APP_ID)));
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
    let count = if crate::notifications::badge_on(cx) {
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

/// The taskbar badge, beside the tray's count.
struct Taskbar(TaskbarBadge);

impl gpui::Global for Taskbar {}

/// Shows the current unread count on the taskbar. Runs when the count
/// changes and when the main window opens. The OS call never blocks the
/// UI thread.
pub fn push_badge(cx: &mut App) {
    let window =
        main_window(cx).and_then(|w| w.update(cx, |_, window, _| native(window)).ok().flatten());
    push_badge_on(window, cx);
}

/// [`push_badge`] from inside a callback of the main window, which cannot
/// be reached through its handle there: when it is activated (Windows drops
/// the overlay when the taskbar button is made again).
pub fn push_badge_from(window: &gpui::Window, cx: &mut App) {
    push_badge_on(native(window), cx);
}

fn push_badge_on(window: Option<NativeWindow>, cx: &mut App) {
    if !running(cx) {
        return;
    }
    let Some((count, description)) = cx
        .try_global::<TrayUnread>()
        .map(|t| (t.model.unread(), t.model.menu(&t.text).tooltip))
    else {
        return;
    };
    let Some(update) = cx
        .try_global::<Taskbar>()
        .map(|t| t.0.show(count, window, &description))
    else {
        return;
    };
    match update {
        BadgeUpdate::Done => {}
        #[cfg(target_os = "linux")]
        BadgeUpdate::Later(work) => {
            let task = owncord_bridge::spawn_tokio(cx, work);
            cx.spawn(async move |_| {
                let _ = task.await;
            })
            .detach();
        }
    }
}

/// The window as the OS knows it; `None` under Wayland, which has no ids for
/// windows.
pub(crate) fn native(window: &gpui::Window) -> Option<NativeWindow> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    // The trait's method: `Window` has an inherent `window_handle` too.
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        #[cfg(windows)]
        RawWindowHandle::Win32(h) => Some(NativeWindow::Win32(h.hwnd.get())),
        #[cfg(target_os = "linux")]
        RawWindowHandle::Xcb(h) => Some(NativeWindow::X11(h.window.get())),
        _ => None,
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

/// Whether a quit would lose a recovery secret nobody saved yet; the window
/// that shows it comes forward then. True once for each secret.
pub fn held_for_secret(cx: &mut App) -> bool {
    let held = running(cx) && feat_settings::KeptSecret::holds_quit(cx);
    if held {
        bring_forward(cx);
    }
    held
}

/// Whether no quit has started.
pub fn running(cx: &App) -> bool {
    Quit::phase(cx).is_none_or(|p| p == QuitPhase::Running)
}

/// The settings the window rules read.
struct WindowSettings(Arc<SettingsStore>);

impl gpui::Global for WindowSettings {}

/// Reads Close to tray from `store` from now on.
pub fn follow_settings(store: Arc<SettingsStore>, cx: &mut App) {
    cx.set_global(WindowSettings(store));
}

/// Whether closing the last window keeps the app in its tray; on before
/// [`follow_settings`].
fn close_to_tray(cx: &App) -> bool {
    cx.try_global::<WindowSettings>()
        .is_none_or(|WindowSettings(store)| {
            store.group(SettingGroup::App).bool(registry::CLOSE_TO_TRAY)
        })
}

/// The window went away through the tray's Show/Hide, which keeps the app
/// whatever Close to tray says.
struct HiddenToTray(bool);

impl gpui::Global for HiddenToTray {}

/// How long an app that started without a window waits for a tray to show its
/// icon, before it opens the window after all. At login the tray often comes
/// up after the app.
pub const TRAY_WAIT: Duration = Duration::from_secs(10);

/// The app started without a window and still waits for its tray.
struct AwaitingTray(bool);

impl gpui::Global for AwaitingTray {}

/// Whether this start leaves the window in the tray (D-361): the system
/// started the app and the user asked for it.
#[must_use]
pub fn starts_hidden(at_login: bool, store: &SettingsStore) -> bool {
    at_login
        && store
            .group(SettingGroup::App)
            .bool(registry::START_MINIMIZED)
}

/// The app runs without a window from here on. Without a tray to open it
/// from, the window opens after [`TRAY_WAIT`].
pub fn start_hidden(cx: &mut App) {
    cx.set_global(HiddenToTray(true));
    cx.set_global(AwaitingTray(true));
    cx.spawn(async move |cx| {
        cx.background_executor().timer(TRAY_WAIT).await;
        cx.update(|cx| {
            cx.set_global(AwaitingTray(false));
            if running(cx) && !tray_live(cx) && main_window(cx).is_none() {
                tracing::info!("no tray shows the app: opening its window");
                bring_forward(cx);
            }
        });
    })
    .detach();
}

fn hidden_to_tray(cx: &App) -> bool {
    cx.try_global::<HiddenToTray>().is_some_and(|h| h.0)
}

/// Whether the app goes on without a window: a live tray can bring it
/// back, and the user hid it there or has Close to tray on (D-42, D-185).
fn stays_in_tray(cx: &App) -> bool {
    running(cx) && tray_live(cx) && (hidden_to_tray(cx) || close_to_tray(cx))
}

/// A window closed: forget it if it was the main window. Without the main
/// window, whose return only a live tray offers, or without any window, the
/// app quits unless it stays in that tray (D-42). Windows of a call do not keep
/// it.
pub fn window_closed(cx: &mut App, id: WindowId) {
    let main = main_window(cx).is_some_and(|w| w.window_id() == id);
    if main {
        // Not `MainWindow::opened`: only the step below may quit, so a
        // recovery secret that holds it is asked about.
        cx.set_global(MainWindow::default());
        owncord_services::set_pictures_in_view(false, cx);
    }
    if main || cx.windows().is_empty() {
        // Later: the closed window lets go of what it showed first.
        cx.defer(move |cx| {
            let gone = main_window(cx).is_none();
            if !((main && gone) || cx.windows().is_empty()) {
                return;
            }
            if !stays_in_tray(cx) {
                quit(cx);
            } else if main && gone && !hidden_to_tray(cx) {
                crate::tray::tell_once(cx);
            }
        });
    }
}

pub(crate) fn main_window(cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<MainWindow>().and_then(|w| w.handle)
}

/// How long a link that arrived before its server's channels loaded (a
/// link that started the app) waits for them.
pub const PENDING_LINK_TTL: Duration = Duration::from_secs(60);

/// The newest link still waiting for its server's channel tree.
#[derive(Default)]
struct PendingLink(Option<(DeepLink, Instant)>);

impl gpui::Global for PendingLink {}

/// The single-instance listener, kept for the app's lifetime.
pub struct InstanceListener(pub InstanceServer);

impl gpui::Global for InstanceListener {}

/// Quits through the shutdown sequence (section 3.6). Its start switches
/// the single-instance listener to answering "shutting down" (wired in
/// `app.rs`), so a launch that arrives now waits for this process to end
/// and then starts.
///
/// A new recovery secret that waits to be saved is shown first, once.
pub fn quit(cx: &mut App) {
    if held_for_secret(cx) {
        return;
    }
    // The tray goes first: nothing may reopen a window now.
    cx.set_global(Tray::default());
    Quit::request(cx);
}

/// Drains `events` for the app's lifetime, applying each in order, and
/// retries a waiting link whenever the channel tree changes. Keep both.
pub fn dispatch(
    mut events: PlatformEvents,
    models: Entity<ViewModels>,
    cx: &mut App,
) -> (Task<()>, Subscription) {
    let pending = watch_pending_links(&models, cx);
    let task = cx.spawn(async move |cx| {
        while let Some(event) = events.next().await {
            cx.update(|cx| apply(event, &models, cx));
        }
    });
    (task, pending)
}

/// Retries the waiting link (if any) each time the channel tree changes,
/// until it opens, is refused, or is older than [`PENDING_LINK_TTL`].
pub fn watch_pending_links(models: &Entity<ViewModels>, cx: &mut App) -> Subscription {
    let tree = models.read(cx).shown_tree().clone();
    let models = models.clone();
    cx.observe(&tree, move |_, cx| {
        let Some((link, since)) = cx.try_global::<PendingLink>().and_then(|p| p.0.clone()) else {
            return;
        };
        cx.set_global(PendingLink(None));
        if since.elapsed() <= PENDING_LINK_TTL && open_link(&link, &models, cx) == Attempt::NotYet {
            cx.set_global(PendingLink(Some((link, since))));
        }
    })
}

/// How long a focus token waits for the event it belongs to.
#[cfg(target_os = "linux")]
const FOCUS_TOKEN_TTL: std::time::Duration = std::time::Duration::from_secs(10);

/// Applies one event. Ignored once a quit has started.
pub fn apply(event: PlatformEvent, models: &Entity<ViewModels>, cx: &mut App) {
    if !running(cx) {
        return;
    }
    match event {
        PlatformEvent::Activate => {}
        PlatformEvent::FocusToken(token) => {
            // The window uses it when the event that follows brings it
            // forward.
            #[cfg(target_os = "linux")]
            {
                gpui_platform_linux::offer_activation_token(Some(token));
                // An event that opens nothing leaves it behind; an old token
                // would keep a later request from the compositor.
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(FOCUS_TOKEN_TTL).await;
                    gpui_platform_linux::offer_activation_token(None);
                })
                .detach();
            }
            #[cfg(not(target_os = "linux"))]
            drop(token);
            return;
        }
        PlatformEvent::Tray(TrayCommand::Open) => {
            // Show/Hide: a window the user is looking at goes to the tray.
            if let Some(window) = main_window(cx)
                && tray_live(cx)
                && in_use(window, cx)
            {
                cx.set_global(HiddenToTray(true));
                let _ = window.update(cx, |_, window, _| window.remove_window());
                return;
            }
        }
        PlatformEvent::TrayShown(shown) => {
            if cx.has_global::<Tray>() {
                cx.global_mut::<Tray>().shown = Some(shown);
            } else {
                cx.set_global(Tray {
                    shown: Some(shown),
                    ..Tray::default()
                });
            }
            // Without a tray a closed window could never come back.
            let awaited = cx.try_global::<AwaitingTray>().is_some_and(|a| a.0);
            if shown || awaited || main_window(cx).is_some() {
                return;
            }
        }
        PlatformEvent::OpenLink(link) => follow_link(link, models, cx),
        PlatformEvent::NoticeLink { token, link } => match crate::alerts::clicked(&token, cx) {
            Some(target) => open_notice(&target, models, cx),
            None => follow_link(link, models, cx),
        },
        PlatformEvent::NotificationActivated(target) => open_notice(&target, models, cx),
        PlatformEvent::Tray(TrayCommand::Quit) => {
            quit(cx);
            return;
        }
        PlatformEvent::Tray(command) => {
            crate::tray::pick(command, cx);
            return;
        }
        _ => {}
    }
    bring_forward(cx);
}

/// Opens `link` now, or once its server's channels are loaded.
fn follow_link(link: DeepLink, models: &Entity<ViewModels>, cx: &mut App) {
    // The newest link wins over what still waits.
    cx.set_global(PendingLink(None));
    cx.set_global(AfterSettings { _watch: None });
    if open_link(&link, models, cx) == Attempt::NotYet {
        cx.set_global(PendingLink(Some((link, Instant::now()))));
    }
}

/// How long a notice or link waits for the settings window to close.
const AFTER_SETTINGS: Duration = Duration::from_secs(60);

/// The notice or link waiting for the settings window to close.
struct AfterSettings {
    _watch: Option<Subscription>,
}

impl gpui::Global for AfterSettings {}

/// Runs `open`, which leads to another place than the one the open settings
/// may hold unsaved edits of: they close first, asking as usual.
fn open_after_settings(
    navigator: &Entity<Navigator>,
    open: impl Fn(&mut App) + 'static,
    cx: &mut App,
) {
    let asked = cx.background_executor().now();
    let watch = cx.observe(navigator, move |navigator, cx| {
        if navigator.read(cx).settings().is_some() {
            return;
        }
        cx.set_global(AfterSettings { _watch: None });
        if cx.background_executor().now().duration_since(asked) < AFTER_SETTINGS {
            open(cx);
        }
    });
    cx.set_global(AfterSettings {
        _watch: Some(watch),
    });
    navigator.update(cx, |n, cx| {
        n.request_close_settings();
        cx.notify();
    });
}

/// The settings go off what a notice or link opened. Without a window they
/// have nothing to ask about. Returns whether anything changed.
fn uncover(navigator: &mut Navigator, window_open: bool) -> bool {
    if window_open {
        navigator.request_close_settings()
    } else {
        navigator.close_settings()
    }
}

/// A click on one of the app's own notices: shows its server, channel and
/// message. Unlike a link, which anyone can write, it may switch servers.
fn open_notice(target: &NoticeTarget, models: &Entity<ViewModels>, cx: &mut App) {
    let NoticeTarget {
        session, channel, ..
    } = *target;
    let m = models.read(cx);
    let signed_in = (m.servers.read(cx).entries().iter()).any(|e| e.session == Some(session));
    let known = m
        .tree_of(session, cx)
        .is_some_and(|t| t.channel(channel).is_some())
        || m.direct.read(cx).is_dm(session, channel);
    if !signed_in || !known {
        tracing::info!("a notice names a conversation that is gone");
        return;
    }
    let navigator = m.navigator.clone();
    let window_open = main_window(cx).is_some();
    let held = window_open && {
        let n = navigator.read(cx);
        n.settings().is_some() && n.session() != Some(session)
    };
    if held {
        let (target, models) = (target.clone(), models.clone());
        open_after_settings(&navigator, move |cx| open_notice(&target, &models, cx), cx);
        return;
    }
    navigator.update(cx, |n, cx| {
        let in_popup = n.session() == Some(session) && n.open_dm() == Some(channel);
        let moved = !in_popup && {
            let opened = n.open_channel(session, channel);
            // A call may have had this channel's chat turned off.
            n.set_chat_hidden(false) || opened
        };
        if uncover(n, window_open) || moved {
            cx.notify();
        }
    });
    if let Some(message) = target.message {
        jump(session, channel, message, cx);
    }
}

fn jump(session: SessionId, channel: ChannelId, message: MessageId, cx: &mut App) {
    if let Some(jump) = cx.try_global::<JumpTo>().map(|j| Rc::clone(&j.0)) {
        jump(session, channel, message, cx);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attempt {
    /// Opened, or nothing to open.
    Done,
    /// The named server is not signed in yet, or no channel tree is loaded.
    NotYet,
    /// Another server is shown, or the channel is not in the loaded tree.
    Refused,
}

/// A link may only navigate or pre-fill (DL-2).
fn open_link(link: &DeepLink, models: &Entity<ViewModels>, cx: &mut App) -> Attempt {
    match link {
        DeepLink::Message { channel, host, .. } | DeepLink::Channel { channel, host } => {
            let Some(session) = session_for(host.as_ref(), models, cx) else {
                return Attempt::NotYet;
            };
            let attempt = open_channel(session, *channel, models, cx);
            if attempt == Attempt::Done
                && let DeepLink::Message { message, .. } = link
            {
                jump(session, *channel, *message, cx);
            }
            attempt
        }
        DeepLink::Invite { code, host, cert } => {
            let invite = InviteInput {
                code: code.clone(),
                host: host.clone(),
                cert: cert.clone(),
            };
            let navigator = models.read(cx).navigator.clone();
            if main_window(cx).is_some() && navigator.read(cx).settings().is_some() {
                let models = models.clone();
                let open = move |cx: &mut App| {
                    ViewModels::open_invite(&models, invite.clone(), cx);
                };
                open_after_settings(&navigator, open, cx);
            } else {
                navigator.update(cx, |n, _| n.close_settings());
                ViewModels::open_invite(models, invite, cx);
            }
            Attempt::Done
        }
    }
}

/// The signed-in session a link targets: the one whose server key equals
/// the link's host, or the active one when the link names none.
fn session_for(
    host: Option<&owncord_client::platform::LinkHost>,
    models: &Entity<ViewModels>,
    cx: &App,
) -> Option<SessionId> {
    let servers = models.read(cx).servers.read(cx);
    match host {
        None => servers.active().and_then(|e| e.session),
        Some(host) => {
            let key = server_key_for(host)?;
            servers
                .entries()
                .iter()
                .find(|e| &*e.key == key.as_str())
                .and_then(|e| e.session)
        }
    }
}

/// Opens `channel` only when it is in that session's channel tree or among
/// its direct messages, so a crafted id never reaches the server as a focus
/// change.
fn open_channel(
    session: SessionId,
    channel: ChannelId,
    models: &Entity<ViewModels>,
    cx: &mut App,
) -> Attempt {
    let m = models.read(cx);
    let tree = m.shown_tree().read(cx);
    match tree.session() {
        // Still loading: wait for it.
        None => return Attempt::NotYet,
        // Another server is shown; links never switch servers.
        Some(shown) if shown != session => {
            tracing::info!("a link names a server that is not the one shown");
            return Attempt::Refused;
        }
        Some(_) => {}
    }
    if tree.channel(channel).is_none() && !m.direct.read(cx).is_dm(session, channel) {
        tracing::info!("a link names a channel this session does not show");
        return Attempt::Refused;
    }
    let navigator = m.navigator.clone();
    let window_open = main_window(cx).is_some();
    navigator.update(cx, |n, cx| {
        let opened = n.open_channel(session, channel);
        if uncover(n, window_open) || opened {
            cx.notify();
        }
    });
    Attempt::Done
}

/// Brings the main window forward, or opens it again when it was closed
/// to the tray (G-261: the OS may only flash it).
pub(crate) fn bring_forward(cx: &mut App) {
    match main_window(cx) {
        Some(handle) => {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
        None => {
            let opening = cx.try_global::<MainWindow>().is_some_and(|w| w.opening);
            if let Some(reopen) = cx.try_global::<ReopenMain>().map(|r| Rc::clone(&r.0))
                && !opening
            {
                reopen(cx);
            }
        }
    }
}
