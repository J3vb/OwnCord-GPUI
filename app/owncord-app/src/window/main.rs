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
/// sidebar away (`docs/design/UI-10.md`).
pub const MIN_WINDOW: Size<gpui::Pixels> = Size {
    width: px(640.),
    height: px(480.),
};

/// The main window and what its rules go by. Only the functions of this file
/// read and write it.
#[derive(Default)]
struct MainWindow {
    /// The window, once open.
    handle: Option<AnyWindowHandle>,
    /// Whether one is being opened, so a launch or click meanwhile does not
    /// open a second.
    opening: bool,
    /// Opens it again (after close-to-tray, D-42).
    reopen: Option<Reopen>,
    /// The settings the window rules read.
    settings: Option<Arc<SettingsStore>>,
    /// When it last lost the focus.
    focus_lost: Option<Instant>,
    /// It went away through the tray's Show/Hide, which keeps the app
    /// whatever Close to tray says.
    hidden_to_tray: bool,
    /// The app started without a window and still waits for its tray.
    awaits_tray: bool,
}

impl gpui::Global for MainWindow {}

/// What opens the main window again.
pub type Reopen = Rc<dyn Fn(&mut App)>;

/// Opens the main window with `reopen` when something asks for it and there
/// is none.
pub fn reopen_with(reopen: Reopen, cx: &mut App) {
    cx.default_global::<MainWindow>().reopen = Some(reopen);
}

/// A main window is being opened.
pub fn opening(cx: &mut App) {
    cx.default_global::<MainWindow>().opening = true;
}

/// The main window opened as `handle`, or failed to (`None`). A
/// window closed before this runs counts as not open. With no window
/// left the app quits, unless it stays in the tray.
pub fn opened(handle: Option<AnyWindowHandle>, cx: &mut App) {
    let handle = handle.filter(|h| cx.windows().iter().any(|w| w.window_id() == h.window_id()));
    let main = cx.default_global::<MainWindow>();
    main.handle = handle;
    main.opening = false;
    if handle.is_some() {
        main.hidden_to_tray = false;
        push_badge(cx);
    }
    if handle.is_none() && cx.windows().is_empty() && !stays_in_tray(cx) {
        quit(cx);
    }
}

/// Asks the OS to draw attention to the main window (a flashing taskbar
/// button), until it is activated. Nothing happens while it is active, or
/// closed to the tray.
pub fn flash(cx: &mut App) {
    if let Some(window) = main_window(cx) {
        window
            .update(cx, |_, window, _| window.request_attention())
            .ok();
    }
}

/// How long after losing the focus the main window still counts as the one
/// the user is in: clicking the tray icon or opening its menu takes it.
const IN_USE_GRACE: Duration = Duration::from_secs(2);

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
    cx.default_global::<MainWindow>().focus_lost = Some(now);
}

/// Whether the user is in `window`, or was a moment ago.
pub(crate) fn in_use(window: AnyWindowHandle, cx: &mut App) -> bool {
    let active = window
        .update(cx, |_, window, _| window.is_window_active())
        .unwrap_or(false);
    let now = cx.background_executor().now();
    active
        || cx
            .try_global::<MainWindow>()
            .and_then(|w| w.focus_lost)
            .is_some_and(|lost| now.saturating_duration_since(lost) < IN_USE_GRACE)
}

/// The window as the OS knows it; `None` under Wayland, which has no ids for
/// windows.
pub(crate) fn native(window: &gpui::Window) -> Option<NativeWindow> {
    use raw_window_handle::HasWindowHandle;
    #[cfg(any(windows, target_os = "linux"))]
    use raw_window_handle::RawWindowHandle;
    // The trait's method: `Window` has an inherent `window_handle` too.
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        #[cfg(windows)]
        RawWindowHandle::Win32(h) => Some(NativeWindow::Win32(h.hwnd.get())),
        #[cfg(target_os = "linux")]
        RawWindowHandle::Xcb(h) => Some(NativeWindow::X11(h.window.get())),
        _ => None,
    }
}

/// Reads Close to tray from `store` from now on.
pub fn read_settings_from(store: Arc<SettingsStore>, cx: &mut App) {
    cx.default_global::<MainWindow>().settings = Some(store);
}

/// Whether closing the last window keeps the app in its tray; on before
/// [`read_settings_from`].
fn close_to_tray(cx: &App) -> bool {
    cx.try_global::<MainWindow>()
        .and_then(|w| w.settings.as_ref())
        .is_none_or(|store| store.group(SettingGroup::App).bool(registry::CLOSE_TO_TRAY))
}

/// How long an app that started without a window waits for a tray to show its
/// icon, before it opens the window after all. At login the tray often comes
/// up after the app.
pub const TRAY_WAIT: Duration = Duration::from_secs(10);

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
    let main = cx.default_global::<MainWindow>();
    main.hidden_to_tray = true;
    main.awaits_tray = true;
    cx.spawn(async move |cx| {
        cx.background_executor().timer(TRAY_WAIT).await;
        cx.update(|cx| {
            cx.default_global::<MainWindow>().awaits_tray = false;
            if running(cx) && !tray_live(cx) && main_window(cx).is_none() {
                tracing::info!("no tray shows the app: opening its window");
                bring_forward(cx);
            }
        });
    })
    .detach();
}

/// Whether an app that started without a window still waits for its tray.
pub(crate) fn waits_for_tray(cx: &App) -> bool {
    cx.try_global::<MainWindow>().is_some_and(|w| w.awaits_tray)
}

fn hidden_to_tray(cx: &App) -> bool {
    cx.try_global::<MainWindow>()
        .is_some_and(|w| w.hidden_to_tray)
}

/// The tray's Show/Hide takes `window`, the main one, away; the app goes on
/// without it.
pub(crate) fn hide_to_tray(window: AnyWindowHandle, cx: &mut App) {
    cx.default_global::<MainWindow>().hidden_to_tray = true;
    let _ = window.update(cx, |_, window, _| window.remove_window());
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
        // Not `opened`: only the step below may quit, so a recovery secret
        // that holds it is asked about.
        let state = cx.default_global::<MainWindow>();
        state.handle = None;
        state.opening = false;
        owncord_services::main_window_gone(cx);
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
            let reopen = cx
                .try_global::<MainWindow>()
                .filter(|w| !w.opening)
                .and_then(|w| w.reopen.clone());
            if let Some(reopen) = reopen {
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
    let reopen = Rc::new(move |cx: &mut App| {
        if !crate::desktop::running(cx) {
            return;
        }
        opening(cx);
        crate::window::graphics::try_card(cx);
        let shell = open_shell(&m, &r, &n, size, cx);
        cx.spawn(async move |cx| {
            let shell = shell.await;
            if let Err(e) = &shell {
                tracing::error!(error = %e, "the main window did not open again");
            }
            cx.update(|cx| {
                let window = shell.ok().map(|(w, _)| w);
                if !crate::desktop::running(cx) {
                    // Quit started meanwhile: this window goes too.
                    if let Some(w) = window {
                        let _ = w.update(cx, |_, window, _| window.remove_window());
                    }
                    return;
                }
                opened(window, cx);
                if let Some(w) = window {
                    w.update(cx, |_, window, cx| {
                        crate::window::graphics::watch_first_frame(window, cx);
                    })
                    .ok();
                }
            });
        })
        .detach();
    });
    reopen_with(reopen, cx);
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
    opening(cx);
    let shell = open_shell(&models, &registry, &notices, config.window_size, cx);
    let on_started = config.on_started;
    cx.spawn(async move |cx| {
        let window = match shell.await {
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
        cx.update(|cx| opened(Some(window), cx));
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
    let (place, display_id) = crate::window::place::opening(saved, size, MIN_WINDOW, cx);
    let options = WindowOptions {
        window_bounds: Some(place),
        display_id,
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
            crate::window::drawing::follow_window(window, cx);
            crate::window::place::follow(&m, window, cx);
            crate::follow::time_format::follow_zone(&m, window, cx);
            crate::window::main::watch_focus(window, cx);
            AppShell::new(m, registry, window, cx).with_notices(notices)
        })
    })
}
