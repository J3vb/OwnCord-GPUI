//! The main window: opening it, closing it to the tray and bringing it
//! back, and whether the user is in it.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AppContext as _, Entity, Size, Task, WindowId, WindowOptions, px,
};
use owncord_bridge::Quit;
use owncord_client::platform::{self as os, NativeWindow};
use owncord_client::settings::registry;
use owncord_client::{ClientHandle, SettingGroup, SettingsStore};
use owncord_ui::DestinationRegistry;
use owncord_ui::text::{Key, Text};
use owncord_viewmodel::ViewModels;

use crate::app::{RunConfig, Started};
use crate::desktop::taskbar::push_badge;
use crate::desktop::tray::tray_live;
use crate::desktop::{quit, running};
use crate::window::shell::AppShell;

/// The smallest window the shell lays out: below 900 px wide it folds the
/// sidebar away (`docs/design.md` UI-10).
pub const MIN_WINDOW: Size<gpui::Pixels> = Size {
    width: px(640.),
    height: px(480.),
};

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
pub fn watch_focus(
    window: &mut gpui::Window,
    cx: &mut gpui::Context<crate::window::shell::AppShell>,
) {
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
pub(crate) fn in_use(window: AnyWindowHandle, cx: &mut App) -> bool {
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
pub(crate) struct HiddenToTray(pub(crate) bool);

impl gpui::Global for HiddenToTray {}

/// How long an app that started without a window waits for a tray to show its
/// icon, before it opens the window after all. At login the tray often comes
/// up after the app.
pub const TRAY_WAIT: Duration = Duration::from_secs(10);

/// The app started without a window and still waits for its tray.
pub(crate) struct AwaitingTray(pub(crate) bool);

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
                crate::desktop::tray_words::tell_once(cx);
            }
        });
    }
}

pub(crate) fn main_window(cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<MainWindow>().and_then(|w| w.handle)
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

/// Close-to-tray (D-42) closes the window; Open builds it again over the same
/// view models. The first window of a start in the tray opens this way too.
pub(crate) fn keep_reopening(
    size: Size<gpui::Pixels>,
    models: &Entity<ViewModels>,
    registry: &Rc<DestinationRegistry>,
    notices: &Rc<[gpui::AnyView]>,
    cx: &mut App,
) {
    let (m, r, n) = (models.clone(), Rc::clone(registry), Rc::clone(notices));
    cx.set_global(ReopenMain(Rc::new(move |cx| {
        if !crate::desktop::running(cx) {
            return;
        }
        MainWindow::opening(cx);
        crate::window::graphics::try_card(cx);
        let opened = open_shell(&m, &r, &n, size, cx);
        cx.spawn(async move |cx| {
            let opened = opened.await;
            if let Err(e) = &opened {
                tracing::error!(error = %e, "the main window did not open again");
            }
            cx.update(|cx| {
                let window = opened.ok().map(|(w, _)| w);
                if !crate::desktop::running(cx) {
                    // Quit started meanwhile: this window goes too.
                    if let Some(w) = window {
                        let _ = w.update(cx, |_, window, _| window.remove_window());
                    }
                    return;
                }
                MainWindow::opened(window, cx);
                if let Some(w) = window {
                    w.update(cx, |_, window, cx| {
                        crate::window::graphics::watch_first_frame(window, cx);
                    })
                    .ok();
                }
            });
        })
        .detach();
    })));
}

pub(crate) fn open_main_window(
    config: RunConfig,
    models: Entity<ViewModels>,
    registry: Rc<DestinationRegistry>,
    notices: Rc<[gpui::AnyView]>,
    client: ClientHandle,
    logs: Option<PathBuf>,
    cx: &mut App,
) {
    MainWindow::opening(cx);
    let opened = open_shell(&models, &registry, &notices, config.window_size, cx);
    let on_started = config.on_started;
    cx.spawn(async move |cx| {
        let opened = opened.await;
        let window = match opened {
            Ok((window, _)) => window,
            Err(e) => {
                tracing::error!(error = %e, "the main window did not open");
                let reason = Text::new(Key::StartNoWindow).resolve();
                // It waits for the user, so not on the UI thread.
                cx.background_executor()
                    .spawn(async move { crate::process::failure::show(&reason, logs.as_deref()) })
                    .await;
                cx.update(Quit::request);
                return;
            }
        };
        cx.update(|cx| MainWindow::opened(Some(window), cx));
        window
            .update(cx, |_, window, cx| {
                crate::window::graphics::watch_first_frame(window, cx);
            })
            .ok();
        if let Some(f) = on_started {
            cx.update(|cx| f(Started { client, models }, cx));
        }
    })
    .detach();
}

fn open_shell(
    models: &Entity<ViewModels>,
    registry: &Rc<DestinationRegistry>,
    notices: &Rc<[gpui::AnyView]>,
    size: Size<gpui::Pixels>,
    cx: &mut App,
) -> Task<gpui::Result<(gpui::AnyWindowHandle, Entity<AppShell>)>> {
    let saved = models.read(cx).layout.read(cx).window();
    let place = crate::window::place::opening(saved, size, MIN_WINDOW, cx);
    let options = WindowOptions {
        window_bounds: Some(place),
        window_min_size: Some(MIN_WINDOW),
        app_id: Some(os::APP_ID.to_owned()),
        ..owncord_ui::chrome::window_options()
    };
    let (m, registry, notices) = (models.clone(), Rc::clone(registry), Rc::clone(notices));
    owncord_ui::kit::open_window(options, cx, move |window, cx| {
        owncord_ui::chrome::request_client_decorations(window);
        window.set_window_title(&Text::new(Key::TrayTooltip).resolve());
        cx.new(|cx| {
            crate::follow::appearance::follow_os(window, cx);
            crate::process::health::follow_window(window, cx);
            crate::window::place::follow(&m, window, cx);
            crate::window::main::watch_focus(window, cx);
            AppShell::new(m, registry, window, cx).with_notices(notices)
        })
    })
}
