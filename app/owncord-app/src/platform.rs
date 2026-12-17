//! Platform events on the UI thread (design note
//! `docs/architecture-notes/platform.md` sections 1-3): later launches,
//! deep links, and (with their adapters) tray and notification clicks.
//! Only this module turns them into window and `Navigator` changes.

use std::time::{Duration, Instant};

use gpui::{AnyWindowHandle, App, Entity, Subscription, Task};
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
pub fn quit(cx: &mut App) {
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
    let tree = models.read(cx).tree.clone();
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

/// Applies one event. Ignored once a quit has started.
pub fn apply(event: PlatformEvent, models: &Entity<ViewModels>, cx: &mut App) {
    if Quit::phase(cx).is_some_and(|p| p != QuitPhase::Running) {
        return;
    }
    match event {
        PlatformEvent::Activate | PlatformEvent::Tray(TrayCommand::Open) => {}
        PlatformEvent::OpenLink(link) => {
            // The newest link wins over one still waiting.
            cx.set_global(PendingLink(None));
            if open_link(&link, models, cx) == Attempt::NotYet {
                cx.set_global(PendingLink(Some((link, Instant::now()))));
            }
        }
        PlatformEvent::NotificationActivated(target) => {
            let known = models
                .read(cx)
                .servers
                .read(cx)
                .entries()
                .iter()
                .any(|e| e.session == Some(target.session));
            if known {
                _ = open_channel(target.session, target.channel, models, cx);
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
            match session_for(host.as_ref(), models, cx) {
                Some(session) => open_channel(session, *channel, models, cx),
                None => Attempt::NotYet,
            }
        }
        // Registration invites pre-fill the registration screen once it
        // exists (docs/parity.md); until then the window only comes forward.
        DeepLink::Invite { .. } => Attempt::Done,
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
fn open_channel(
    session: SessionId,
    channel: ChannelId,
    models: &Entity<ViewModels>,
    cx: &mut App,
) -> Attempt {
    let m = models.read(cx);
    let tree = m.tree.read(cx);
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
    if tree.channel(channel).is_none() {
        tracing::info!("a link names a channel this session does not show");
        return Attempt::Refused;
    }
    let navigator = m.navigator.clone();
    navigator.update(cx, |n, cx| {
        if n.open_channel(session, channel) {
            cx.notify();
        }
    });
    Attempt::Done
}

/// Brings the main window forward (G-261: the OS may only flash it).
fn bring_forward(cx: &mut App) {
    let Some(handle) = cx.try_global::<MainWindow>().and_then(|w| w.0) else {
        return;
    };
    let _ = handle.update(cx, |_, window, _| window.activate_window());
}
