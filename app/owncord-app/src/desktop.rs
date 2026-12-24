//! What the app and the system's desktop tell each other. The system's
//! events arrive here on the UI thread (design note
//! `docs/architecture-notes/platform.md` sections 1-3): later launches,
//! deep links, and (with their adapters) tray and notification clicks.
//! [`apply`] turns them into window and `Navigator` changes, the latter
//! through [`links`] and `notices`.

pub mod idle;
pub mod links;
mod notices;
pub mod taskbar;
pub mod tray;
pub mod tray_words;
#[cfg(windows)]
pub(crate) mod youtube;

use gpui::{App, Entity, Subscription, Task};
use owncord_bridge::{Quit, QuitPhase};
use owncord_client::platform::{InstanceServer, PlatformEvent, PlatformEvents, TrayCommand};
use owncord_viewmodel::ViewModels;

use crate::desktop::links::{follow_link, watch_pending_links};
use crate::desktop::notices::open_notice;
use crate::desktop::tray::{Tray, tray_live};
use crate::window::main::{AwaitingTray, HiddenToTray, bring_forward, in_use, main_window};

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

/// The single-instance listener, kept for the app's lifetime.
pub struct InstanceListener(pub InstanceServer);

impl gpui::Global for InstanceListener {}

/// Quits through the shutdown sequence (section 3.6). Its start switches
/// the single-instance listener to answering "shutting down" (wired in
/// `app/quit.rs`), so a launch that arrives now waits for this process to end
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
            crate::desktop::tray_words::pick(command, cx);
            return;
        }
        _ => {}
    }
    bring_forward(cx);
}
