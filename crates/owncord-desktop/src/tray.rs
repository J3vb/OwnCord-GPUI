//! The tray model (design note `docs/architecture-notes/platform.md`
//! section 4): what the tray shows, independent of how the OS draws it.
//! `owncord-platform::tray` draws a [`TrayMenu`] and reports clicks as
//! `TrayCommand`s.

use std::fmt;
use std::sync::Arc;

pub use owncord_platform::tray::{TrayEntry, TrayEntryKind, TrayIcon, TrayState};
use owncord_platform::tray::{TrayEvent, TrayHandler};
use owncord_proto::payloads::UserStatus;

use crate::event::{PlatformEvent, PlatformEventSender, TrayCommand};

/// The tray's text, from the app's UI text table (D-35); this crate holds
/// no UI strings.
#[derive(Clone)]
pub struct TrayText {
    /// The label of each item.
    pub item: fn(TrayCommand) -> String,
    /// The menu that holds the statuses.
    pub status: String,
    /// The tooltip with nothing unread.
    pub tooltip: String,
    /// The tooltip for a count of unread messages.
    pub tooltip_unread: Arc<dyn Fn(u32) -> String + Send + Sync>,
}

impl fmt::Debug for TrayText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TrayText")
            .field("status", &self.status)
            .field("tooltip", &self.tooltip)
            .finish_non_exhaustive()
    }
}

/// The statuses to pick from, as the user bar's menu lists them.
const STATUSES: [TrayCommand; 4] = [
    TrayCommand::Status(UserStatus::Online),
    TrayCommand::Status(UserStatus::Idle),
    TrayCommand::Status(UserStatus::Dnd),
    TrayCommand::Status(UserStatus::Invisible),
];

/// The number the OS menu carries for `command`; [`command_of`] reads it
/// back.
fn number_of(command: TrayCommand) -> u8 {
    match command {
        TrayCommand::Open => 0,
        TrayCommand::Status(UserStatus::Online) => 1,
        TrayCommand::Status(UserStatus::Idle) => 2,
        TrayCommand::Status(UserStatus::Dnd) => 3,
        TrayCommand::Status(UserStatus::Invisible | UserStatus::Offline) => 4,
        TrayCommand::Mute => 5,
        TrayCommand::Deafen => 6,
        TrayCommand::LogFolder => 7,
        TrayCommand::Quit => 8,
    }
}

fn command_of(number: u8) -> Option<TrayCommand> {
    [
        TrayCommand::Open,
        TrayCommand::Mute,
        TrayCommand::Deafen,
        TrayCommand::LogFolder,
        TrayCommand::Quit,
    ]
    .into_iter()
    .chain(STATUSES)
    .find(|c| number_of(*c) == number)
}

/// The menu and tooltip to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenu {
    /// Items, top to bottom.
    pub items: Vec<TrayEntry>,
    /// The tooltip.
    pub tooltip: String,
    /// The unread badge label ([`crate::badge_label`]); while there is one
    /// the icon carries a red dot and, where the tray host shows text
    /// beside it, the label.
    pub badge: Option<String>,
}

/// The tray's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrayModel {
    unread: u32,
    signed_in: bool,
}

impl TrayModel {
    /// The unread count shown.
    pub fn unread(&self) -> u32 {
        self.unread
    }

    /// Sets the unread count; returns whether the menu changed.
    pub fn set_unread(&mut self, unread: u32) -> bool {
        std::mem::replace(&mut self.unread, unread) != unread
    }

    /// Whether a server is signed in to, which a status and the user's own
    /// mute need; returns whether the menu changed.
    pub fn set_signed_in(&mut self, signed_in: bool) -> bool {
        std::mem::replace(&mut self.signed_in, signed_in) != signed_in
    }

    /// The menu to draw, worded by `text`.
    pub fn menu(&self, text: &TrayText) -> TrayMenu {
        let tooltip = match self.unread {
            0 => text.tooltip.clone(),
            n => (text.tooltip_unread)(n),
        };
        let pick = |command, enabled| TrayEntry {
            label: (text.item)(command),
            enabled,
            kind: TrayEntryKind::Pick(number_of(command)),
        };
        TrayMenu {
            items: vec![
                pick(TrayCommand::Open, true),
                TrayEntry {
                    label: text.status.clone(),
                    enabled: self.signed_in,
                    kind: TrayEntryKind::Menu(
                        STATUSES
                            .map(|s| pick(s, self.signed_in))
                            .into_iter()
                            .collect(),
                    ),
                },
                pick(TrayCommand::Mute, self.signed_in),
                pick(TrayCommand::Deafen, self.signed_in),
                pick(TrayCommand::LogFolder, true),
                pick(TrayCommand::Quit, true),
            ],
            tooltip,
            badge: crate::badge_label(self.unread),
        }
    }
}

impl TrayMenu {
    /// The menu as the OS adapter draws it; `dotted` is the icon with the
    /// unread dot.
    pub fn state(&self, dotted: &TrayIcon) -> TrayState {
        TrayState {
            icon: self.badge.as_ref().map(|_| dotted.clone()),
            label: self.badge.clone(),
            tooltip: self.tooltip.clone(),
            entries: self.items.clone(),
        }
    }
}

/// What a tray event asks of the app; `None` for a number no item has.
fn event_for(event: TrayEvent) -> Option<PlatformEvent> {
    Some(match event {
        TrayEvent::Clicked => PlatformEvent::Tray(TrayCommand::Open),
        TrayEvent::Picked(number) => PlatformEvent::Tray(command_of(number)?),
        TrayEvent::Shown(shown) => PlatformEvent::TrayShown(shown),
    })
}

/// The OS tray icon. Dropping it removes the icon.
#[derive(Debug)]
pub struct SystemTray {
    /// The starting icon with the unread dot.
    #[cfg(any(target_os = "linux", windows))]
    dotted: TrayIcon,
    #[cfg(target_os = "linux")]
    _inner: owncord_platform::tray::LinuxTray,
    #[cfg(windows)]
    _inner: owncord_platform::tray::WindowsTray,
}

/// How a tray starts: at once on the calling thread (Windows: the icon
/// belongs to the UI thread), or later on the runtime (Linux: D-Bus).
/// `Later` exists only on Linux: the Windows tray is not `Send` (G-268).
pub enum TrayStart {
    /// Done; `None` where no tray is available.
    Ready(Option<SystemTray>),
    /// Run this on the tokio runtime.
    #[cfg(target_os = "linux")]
    Later(std::pin::Pin<Box<dyn Future<Output = Option<SystemTray>> + Send>>),
}

impl fmt::Debug for TrayStart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ready(tray) => f.debug_tuple("Ready").field(tray).finish(),
            #[cfg(target_os = "linux")]
            Self::Later(_) => f.write_str("Later"),
        }
    }
}

/// How a tray update runs: at once on the calling thread (Windows), or
/// later on the runtime (Linux: D-Bus). `Later` exists only on Linux for
/// the same reason as [`TrayStart::Later`] (G-268).
pub enum TrayUpdate {
    /// Done, or nothing to do on this OS.
    Done,
    /// Run this on the tokio runtime; it logs a failure and never panics.
    #[cfg(target_os = "linux")]
    Later(std::pin::Pin<Box<dyn Future<Output = ()> + Send>>),
}

impl fmt::Debug for TrayUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Done => f.write_str("Done"),
            #[cfg(target_os = "linux")]
            Self::Later(_) => f.write_str("Later"),
        }
    }
}

impl SystemTray {
    /// Draws `menu` on the live icon. Call on the UI thread. A failure is
    /// logged, not raised: the tray is a convenience.
    pub fn update(&self, menu: &TrayMenu) -> TrayUpdate {
        #[cfg(target_os = "linux")]
        {
            let update = self._inner.update_later(menu.state(&self.dotted));
            TrayUpdate::Later(Box::pin(async move {
                if !update.await {
                    tracing::debug!("the tray ended before an update");
                }
            }))
        }
        #[cfg(windows)]
        {
            if let Err(e) = self._inner.update(&menu.state(&self.dotted)) {
                tracing::debug!(error = %e, "the tray refused an update");
            }
            TrayUpdate::Done
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = menu;
            TrayUpdate::Done
        }
    }

    /// Shows the icon with `menu`; clicks and tray-host changes arrive as
    /// [`PlatformEvent`]s. Call on the UI thread. A tray that is not
    /// available leaves the app without one (closing the window quits,
    /// D-42).
    pub fn start(
        app_id: &str,
        title: &str,
        icon: &TrayIcon,
        menu: &TrayMenu,
        events: PlatformEventSender,
    ) -> TrayStart {
        let handler: TrayHandler = Arc::new(move |e| {
            if let Some(event) = event_for(e) {
                events.offer(event);
            }
        });
        #[cfg(target_os = "linux")]
        {
            let dotted = crate::with_red_dot(icon);
            let (app_id, title, icon, state) = (
                app_id.to_owned(),
                title.to_owned(),
                icon.clone(),
                menu.state(&dotted),
            );
            TrayStart::Later(Box::pin(async move {
                match owncord_platform::tray::LinuxTray::spawn(
                    &app_id, &title, &icon, state, handler,
                )
                .await
                {
                    Ok(inner) => Some(Self {
                        dotted,
                        _inner: inner,
                    }),
                    Err(e) => {
                        tracing::info!(error = %e, "running without a tray");
                        None
                    }
                }
            }))
        }
        #[cfg(windows)]
        {
            let _ = title;
            let dotted = crate::with_red_dot(icon);
            TrayStart::Ready(
                match owncord_platform::tray::WindowsTray::create(
                    app_id,
                    icon,
                    &menu.state(&dotted),
                    handler,
                ) {
                    Ok(inner) => Some(Self {
                        dotted,
                        _inner: inner,
                    }),
                    Err(e) => {
                        tracing::info!(error = %e, "running without a tray");
                        None
                    }
                },
            )
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = (app_id, title, icon, menu, handler);
            TrayStart::Ready(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text() -> TrayText {
        TrayText {
            item: |command| format!("{command:?}"),
            status: "Status".into(),
            tooltip: "App".into(),
            tooltip_unread: Arc::new(|n| format!("App: {n} unread")),
        }
    }

    fn dotted() -> TrayIcon {
        TrayIcon {
            width: 1,
            height: 1,
            rgba: vec![1, 2, 3, 4],
        }
    }

    /// What a pick of each item sends, a menu's items after its label.
    fn picks(items: &[TrayEntry]) -> Vec<Option<PlatformEvent>> {
        items
            .iter()
            .flat_map(|item| match &item.kind {
                TrayEntryKind::Pick(n) => vec![event_for(TrayEvent::Picked(*n))],
                TrayEntryKind::Menu(items) => {
                    let mut all = vec![None];
                    all.extend(picks(items));
                    all
                }
            })
            .collect()
    }

    #[test]
    fn every_item_sends_what_its_label_says() {
        let menu = TrayModel::default().menu(&text());
        let sent = |c| Some(PlatformEvent::Tray(c));
        let status = |s| sent(TrayCommand::Status(s));
        assert_eq!(
            picks(&menu.items),
            [
                sent(TrayCommand::Open),
                None,
                status(UserStatus::Online),
                status(UserStatus::Idle),
                status(UserStatus::Dnd),
                status(UserStatus::Invisible),
                sent(TrayCommand::Mute),
                sent(TrayCommand::Deafen),
                sent(TrayCommand::LogFolder),
                sent(TrayCommand::Quit),
            ]
        );
        assert_eq!(event_for(TrayEvent::Picked(200)), None);
        assert_eq!(event_for(TrayEvent::Clicked), sent(TrayCommand::Open));
        assert_eq!(
            event_for(TrayEvent::Shown(false)),
            Some(PlatformEvent::TrayShown(false))
        );
    }

    #[test]
    fn status_and_mute_wait_for_a_server() {
        let mut m = TrayModel::default();
        let enabled = |m: &TrayModel| {
            let items = m.menu(&text()).items;
            items.iter().map(|i| i.enabled).collect::<Vec<_>>()
        };
        assert_eq!(enabled(&m), [true, false, false, false, true, true]);
        assert!(m.set_signed_in(true));
        assert!(!m.set_signed_in(true));
        assert_eq!(enabled(&m), [true; 6]);
    }

    #[test]
    fn the_tooltip_counts_unread_and_the_icon_gets_a_dot() {
        let mut m = TrayModel::default();
        let menu = m.menu(&text());
        assert_eq!(menu.tooltip, "App");
        let state = menu.state(&dotted());
        assert_eq!((state.icon, state.label), (None, None), "no unread: no dot");
        assert_eq!(state.entries, menu.items);
        assert!(m.set_unread(3));
        assert!(!m.set_unread(3));
        assert_eq!(m.menu(&text()).tooltip, "App: 3 unread");
        m.set_unread(500);
        assert_eq!(m.menu(&text()).tooltip, "App: 500 unread");
        let state = m.menu(&text()).state(&dotted());
        assert_eq!(state.icon, Some(dotted()), "unread: the dot");
        assert_eq!(state.label.as_deref(), Some("9+"));
    }
}
