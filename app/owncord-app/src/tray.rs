//! What the tray's items do (`docs/architecture-notes/platform.md` section
//! 4), their words, and what the app says the first time closing the window
//! leaves it in the tray. Show/Hide and Quit are window rules and live in
//! [`crate::platform`]. After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/{tray,window_prefs}.rs`.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, Global, WeakEntity};
use owncord_client::ClientHandle;
use owncord_client::platform::{TrayCommand, TrayText, can_open_files};
use owncord_client::types::{PresenceChange, SessionId, UserStatus};
use owncord_ui::components::status_label;
use owncord_ui::{Key, Text};
use owncord_viewmodel::ViewModels;

/// Where a status goes; the client outside tests.
pub type SetStatus = Box<dyn Fn(SessionId, UserStatus)>;

/// What the items work on.
pub struct TrayItems {
    models: WeakEntity<ViewModels>,
    set_status: SetStatus,
    /// The log folder, if there is one.
    logs: Option<PathBuf>,
}

impl Global for TrayItems {}

/// Lets the tray's items work on `models` and `client`.
pub fn install(
    client: ClientHandle,
    models: WeakEntity<ViewModels>,
    logs: Option<PathBuf>,
    cx: &mut App,
) {
    let set_status = move |session, status| {
        let change = PresenceChange {
            status: Some(status),
            ..PresenceChange::default()
        };
        if let Err(e) = client.set_presence(session, change) {
            tracing::warn!(error = %e, "status change not queued");
        }
    };
    install_with(models, Box::new(set_status), logs, cx);
}

/// [`install`] with the status going elsewhere (tests).
#[doc(hidden)]
pub fn install_with(
    models: WeakEntity<ViewModels>,
    set_status: SetStatus,
    logs: Option<PathBuf>,
    cx: &mut App,
) {
    cx.set_global(TrayItems {
        models,
        set_status,
        logs,
    });
}

/// Does what an item says. The window stays as it is, open or hidden.
pub fn pick(command: TrayCommand, cx: &mut App) {
    match command {
        TrayCommand::Status(status) => set_status(status, cx),
        TrayCommand::Mute => crate::voice_keys::toggle_mute(cx),
        TrayCommand::Deafen => crate::voice_keys::toggle_deafen(cx),
        TrayCommand::LogFolder => open_log_folder(cx),
        // Window rules, see `platform::apply`.
        _ => {}
    }
}

/// Sets the status, as the user bar's menu does: for every server, through
/// the one that shows.
fn set_status(status: UserStatus, cx: &App) {
    let Some(items) = cx.try_global::<TrayItems>() else {
        return;
    };
    let session = items.models.upgrade().and_then(|m| {
        let servers = m.read(cx).servers.read(cx);
        servers.active().and_then(|e| e.session)
    });
    if let Some(session) = session {
        (items.set_status)(session, status);
    }
}

fn open_log_folder(cx: &App) {
    let folder = cx.try_global::<TrayItems>().and_then(|i| i.logs.as_deref());
    match folder.filter(|_| can_open_files()) {
        Some(folder) => cx.open_with_system(folder),
        None => tracing::warn!("the log folder cannot be opened"),
    }
}

/// Says that the app is still in the tray, the first time closing the
/// window leaves it there. Nothing is remembered while the desktop cannot
/// show it.
pub fn tell_once(cx: &mut App) {
    let models = cx
        .try_global::<TrayItems>()
        .and_then(|i| i.models.upgrade());
    let Some(models) = models else {
        return;
    };
    let layout = models.read(cx).layout.clone();
    if layout.read(cx).tray_told() {
        return;
    }
    let title = Text::new(Key::TrayTooltip).resolve();
    let body = Text::new(Key::TrayStillRunning).resolve();
    if crate::alerts::tell(&title, &body, cx) {
        layout.update(cx, |l, _| l.set_tray_told());
    }
}

/// The tray's words, from the app text table.
pub fn text() -> TrayText {
    let raw = |key| Text::new(key).template().to_owned();
    TrayText {
        item: |command| {
            let key = match command {
                TrayCommand::Status(status) => status_label(status),
                TrayCommand::Mute => Key::TrayMute,
                TrayCommand::Deafen => Key::TrayDeafen,
                TrayCommand::LogFolder => Key::TrayOpenLogs,
                TrayCommand::Quit => Key::TrayQuit,
                _ => Key::TrayShowHide,
            };
            Text::new(key).resolve().to_string()
        },
        status: raw(Key::TrayStatus),
        tooltip: raw(Key::TrayTooltip),
        tooltip_unread: Arc::new(|count| match count {
            1 => Text::new(Key::TrayTooltipUnreadOne).resolve().to_string(),
            n => Text::new(Key::TrayTooltipUnread)
                .arg("count", n.to_string())
                .resolve()
                .to_string(),
        }),
    }
}
