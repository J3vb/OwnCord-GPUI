//! The app's door to OS integration (D-43, design note
//! `docs/architecture/platform.md`): the `owncord-desktop` types and
//! the `owncord-platform` adapters with the small policy between them. The
//! app depends on `owncord-client` only (section 2.4).

use std::path::Path;
use std::sync::Arc;

pub use owncord_desktop::{
    AUTO_IDLE_AFTER, AwayWatch, BadgeUpdate, IDLE_POLL, MAX_BODY_CHARS, MAX_TITLE_CHARS,
    NoNotifier, Notice, NoticeDraft, NoticePlace, NoticeTag, NoticeTarget, NoticeWords, Notifier,
    NotifyOptions, PLATFORM_EVENT_QUEUE, PlatformEvent, PlatformEventSender, PlatformEvents,
    SystemNotifier, SystemTray, TaskbarBadge, TrayCommand, TrayEntry, TrayEntryKind, TrayIcon,
    TrayMenu, TrayModel, TrayStart, TrayText, TrayUpdate, plain_body, platform_events,
};
use owncord_persist::AppPaths;
use owncord_platform::autostart::{self, LoginEntry};
pub use owncord_platform::display_on::DisplayOn;
pub use owncord_platform::global_keys;
pub use owncord_platform::idle::system_idle;
pub use owncord_platform::install::program;
pub use owncord_platform::instance::{
    self, InstanceError, InstanceLock, InstanceOptions, InstanceRequest, InstanceServer, Launch,
    Reply, ShutdownSwitch, Startup, launch_from_args, started_at_login,
};
pub use owncord_platform::player;
pub use owncord_platform::process::{
    ErrorFile, can_open_folders, give_large_blocks_back, memory_mib, show_message, start_again,
    terminate_requested,
};
pub use owncord_platform::programs;
pub use owncord_platform::realtime::{drop_realtime_priority, realtime_limits};
pub use owncord_platform::region::region;
pub use owncord_platform::scheme::Registration;
pub use owncord_platform::stack;
pub use owncord_platform::system::System;
pub use owncord_platform::taskbar::NativeWindow;
pub use owncord_platform::window as native_window;
pub use owncord_text::deep_link::{self, DeepLink, DeepLinkError, InviteCode, LinkCert, LinkHost};
use owncord_transport::{AddrPolicy, ServerAddr, ServerKey};
use owncord_voice_api::ScreenSource;

/// Whether any of `window` is on the shared `screen`; no for a shared window,
/// and where the system does not say (Wayland). Asks the system: call it off
/// the UI thread.
pub fn window_is_on(window: NativeWindow, screen: ScreenSource) -> bool {
    match screen {
        ScreenSource::Screen { monitor } => owncord_platform::screen::window_is_on(window, monitor),
        _ => false,
    }
}

/// The app id everywhere (section 13).
pub const APP_ID: &str = "com.owncord.native";

/// The name the OS shows during the transition (section 13).
pub const DISPLAY_NAME: &str = "OwnCord (Native)";

/// The app's login entry (D-360).
const LOGIN_ENTRY: LoginEntry<'static> = LoginEntry {
    app_id: APP_ID,
    display_name: DISPLAY_NAME,
    value_name: "OwnCordNative",
};

/// Whether the app starts when the user signs in to the computer; `None`
/// when the system does not say. Blocking: call it off the UI thread, like
/// the two below.
#[must_use]
pub fn launch_at_login() -> Option<bool> {
    autostart::is_on(LOGIN_ENTRY)
        .inspect_err(|e| tracing::warn!(error = %e, "launch at login could not be read"))
        .ok()
}

/// Turns that on or off; `false` when the system refused.
#[must_use]
pub fn set_launch_at_login(on: bool) -> bool {
    program()
        .and_then(|exe| autostart::set(LOGIN_ENTRY, &exe, on))
        .inspect_err(|e| tracing::warn!(error = %e, on, "launch at login was not changed"))
        .is_ok()
}

/// Points a login entry whose program is gone at this app.
pub fn repair_login_entry() {
    let repaired = program().and_then(|exe| autostart::repair(LOGIN_ENTRY, &exe));
    match repaired {
        Ok(true) => tracing::info!("the login entry points at this app again"),
        Ok(false) => {}
        Err(e) => tracing::warn!(error = %e, "the login entry was not checked"),
    }
}

/// Gives the process its app id and registers its display name (Windows:
/// toasts and the taskbar group under it). Call in `main` after logging
/// starts and before the app runs; nothing to do elsewhere.
pub fn set_process_app_id() {
    #[cfg(windows)]
    if let Err(e) = owncord_platform::notify::set_process_app_id(APP_ID, DISPLAY_NAME) {
        tracing::warn!(error = %e, "the app id was not set");
    }
}

/// Whether the system lets the app show notifications; `None` where it has
/// no such switch, or does not say. Asks the OS: call it off the UI thread.
pub fn notifications_allowed() -> Option<bool> {
    #[cfg(windows)]
    return owncord_platform::notify::allowed(APP_ID);
    #[cfg(not(windows))]
    None
}

/// The system page where the user allows them.
pub const NOTIFICATION_SETTINGS_URL: &str = "ms-settings:notifications";

/// Where a launch looks for the running app: in its usual place, and at the
/// lock on the files both would write.
#[must_use]
pub fn instance_options() -> InstanceOptions {
    let paths = AppPaths::discover().ok();
    InstanceOptions {
        data: paths.map(|p| p.data_dir().to_path_buf()),
        ..InstanceOptions::default()
    }
}

/// Removes what an earlier run that ended badly left half written. Before
/// anything is opened, and only with the lock: what another process writes
/// looks the same.
pub fn clean_up(_: &InstanceLock) {
    if let Ok(paths) = AppPaths::discover() {
        owncord_persist::clean_up(&paths);
    }
}

/// This launch's request: the command line (DL-3) and the activation token
/// the desktop gave it, if any (G-261).
pub fn launch_request() -> InstanceRequest {
    let token = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
        .into_iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    InstanceRequest {
        launch: launch_from_args(std::env::args_os().skip(1)),
        activation_token: token,
    }
}

/// The event a launch asks for. A link that does not parse still brings the
/// window forward; its text is never logged.
pub fn event_for(launch: &Launch) -> PlatformEvent {
    match launch {
        Launch::Activate => PlatformEvent::Activate,
        Launch::OpenLink(raw) => match deep_link::parse(raw) {
            Ok(link) => match deep_link::notice_token(raw) {
                Some(token) => PlatformEvent::NoticeLink {
                    token: token.to_owned(),
                    link,
                },
                None => PlatformEvent::OpenLink(link),
            },
            Err(e) => {
                tracing::info!(error = %e, "ignoring a launch link");
                PlatformEvent::Activate
            }
        },
    }
}

/// The handler the primary serves later launches with: each request
/// becomes one queued event, after its activation token if it had one,
/// answered busy when the queue is full.
pub fn instance_handler(events: PlatformEventSender) -> instance::RequestHandler {
    Arc::new(move |request: InstanceRequest| {
        if let Some(token) = request.activation_token {
            events.offer(PlatformEvent::FocusToken(token));
        }
        if events.offer(event_for(&request.launch)) {
            Reply::Accepted
        } else {
            Reply::Busy
        }
    })
}

/// Registers the `owncord-next://` handler for this binary (design note
/// section 3), on the blocking pool.
///
/// # Errors
///
/// The OS error when the registration cannot be written.
pub async fn register_link_handler(exe: &Path) -> std::io::Result<Registration> {
    let exe = exe.to_path_buf();
    tokio::task::spawn_blocking(move || {
        owncord_platform::scheme::register(
            owncord_platform::scheme::SchemeSpec {
                scheme: deep_link::SCHEME,
                app_id: APP_ID,
                display_name: DISPLAY_NAME,
            },
            &exe,
        )
    })
    .await
    .map_err(std::io::Error::other)?
}

/// The server key a link's host names, when it is a valid server address
/// (DL-1).
pub fn server_key_for(host: &LinkHost) -> Option<ServerKey> {
    ServerAddr::parse(host.as_str(), AddrPolicy::default())
        .ok()
        .map(|a| a.key().clone())
}

/// The server key of an address as typed or pasted, when it is a valid one:
/// the one a sign-in there or a saved server gets.
pub fn server_key_of(address: &str) -> Option<ServerKey> {
    ServerAddr::parse_typed(address, AddrPolicy::default())
        .ok()
        .map(|a| a.key().clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_launch_becomes_one_event_and_a_bad_link_only_activates() {
        assert_eq!(event_for(&Launch::Activate), PlatformEvent::Activate);
        assert!(matches!(
            event_for(&Launch::OpenLink("owncord-next://channel/3".into())),
            PlatformEvent::OpenLink(DeepLink::Channel { .. })
        ));
        assert_eq!(
            event_for(&Launch::OpenLink("owncord://channel/3".into())),
            PlatformEvent::Activate
        );
    }

    #[test]
    fn the_handler_reports_a_full_queue_as_busy() {
        let (tx, _rx) = platform_events();
        let handler = instance_handler(tx);
        let req = InstanceRequest {
            launch: Launch::Activate,
            activation_token: None,
        };
        for _ in 0..PLATFORM_EVENT_QUEUE {
            assert_eq!(handler(req.clone()), Reply::Accepted);
        }
        assert_eq!(handler(req), Reply::Busy);
    }

    #[test]
    fn a_link_host_maps_to_the_same_key_as_the_typed_address() {
        let host = LinkHost::new("Chat.Example.org:8443").unwrap();
        let typed =
            ServerAddr::parse("https://chat.example.org:8443/", AddrPolicy::default()).unwrap();
        assert_eq!(server_key_for(&host).as_ref(), Some(typed.key()));
        assert_eq!(server_key_for(&LinkHost::new("a@b").unwrap()), None);
    }
}
