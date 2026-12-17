//! Platform events on the UI thread (design note
//! `docs/architecture-notes/platform.md` sections 1-3): later launches,
//! deep links, and (with their adapters) tray and notification clicks.
//! Only this module turns them into window and `Navigator` changes.

use gpui::{AnyWindowHandle, App, Entity, Task};
use owncord_bridge::{Quit, QuitPhase};
use owncord_client::platform::{
    DeepLink, InstanceServer, PlatformEvent, PlatformEvents, TrayCommand, server_key_for,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_viewmodel::ViewModels;

/// The main window, once open.
#[derive(Default)]
pub struct MainWindow(pub Option<AnyWindowHandle>);

impl gpui::Global for MainWindow {}

/// The single-instance listener, told first when the app quits.
pub struct InstanceListener(pub InstanceServer);

impl gpui::Global for InstanceListener {}

/// Quits through the shutdown sequence (section 3.6), after telling the
/// single-instance listener to answer "shutting down", so a launch that
/// arrives now waits for this process to end and then starts.
pub fn quit(cx: &mut App) {
    if let Some(listener) = cx.try_global::<InstanceListener>() {
        listener.0.begin_shutdown();
    }
    Quit::request(cx);
}

/// Drains `events` for the app's lifetime, applying each in order.
pub fn dispatch(mut events: PlatformEvents, models: Entity<ViewModels>, cx: &mut App) -> Task<()> {
    cx.spawn(async move |cx| {
        while let Some(event) = events.next().await {
            cx.update(|cx| apply(event, &models, cx));
        }
    })
}

/// Applies one event. Ignored once a quit has started.
pub fn apply(event: PlatformEvent, models: &Entity<ViewModels>, cx: &mut App) {
    if Quit::phase(cx).is_some_and(|p| p != QuitPhase::Running) {
        return;
    }
    match event {
        PlatformEvent::Activate | PlatformEvent::Tray(TrayCommand::Open) => {}
        PlatformEvent::OpenLink(link) => open_link(&link, models, cx),
        PlatformEvent::NotificationActivated(target) => {
            let known = models
                .read(cx)
                .servers
                .read(cx)
                .entries()
                .iter()
                .any(|e| e.session == Some(target.session));
            if known {
                open_channel(target.session, target.channel, models, cx);
            }
        }
        PlatformEvent::Tray(TrayCommand::Quit) => {
            quit(cx);
            return;
        }
        _ => {}
    }
    bring_forward(cx);
}

/// A link may only navigate or pre-fill (DL-2).
fn open_link(link: &DeepLink, models: &Entity<ViewModels>, cx: &mut App) {
    match link {
        DeepLink::Message { channel, host, .. } | DeepLink::Channel { channel, host } => {
            match session_for(host.as_ref(), models, cx) {
                Some(session) => open_channel(session, *channel, models, cx),
                None => tracing::info!("a link names a server that is not signed in"),
            }
        }
        // Registration invites pre-fill the registration screen once it
        // exists (docs/parity.md); until then the window only comes forward.
        DeepLink::Invite { .. } => {}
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

/// Opens `channel` only when it is in that session's channel tree, so a
/// crafted id never reaches the server as a focus change.
fn open_channel(session: SessionId, channel: ChannelId, models: &Entity<ViewModels>, cx: &mut App) {
    let m = models.read(cx);
    let tree = m.tree.read(cx);
    if tree.session() != Some(session) || tree.channel(channel).is_none() {
        tracing::info!("a link names a channel this session does not show");
        return;
    }
    let navigator = m.navigator.clone();
    navigator.update(cx, |n, cx| {
        if n.open_channel(session, channel) {
            cx.notify();
        }
    });
}

/// Brings the main window forward (G-261: the OS may only flash it).
fn bring_forward(cx: &mut App) {
    let Some(handle) = cx.try_global::<MainWindow>().and_then(|w| w.0) else {
        return;
    };
    let _ = handle.update(cx, |_, window, _| window.activate_window());
}
