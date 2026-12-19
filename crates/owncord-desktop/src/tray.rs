//! The tray model (design note `docs/architecture-notes/platform.md`
//! section 4): what the tray shows, independent of how the OS draws it.
//! `owncord-platform::tray` draws a [`TrayMenu`] and reports clicks as
//! `TrayCommand`s.

use std::fmt;
use std::sync::Arc;

pub use owncord_platform::tray::TrayIcon;
pub use owncord_platform::tray::TrayState;
use owncord_platform::tray::{TrayAction, TrayEntry, TrayEvent, TrayHandler};

use crate::event::{PlatformEvent, PlatformEventSender, TrayCommand};

/// Most unread messages the tooltip counts exactly.
pub const MAX_COUNTED_UNREAD: u32 = 99;

/// The tray's text, from the app's UI text table (D-35); this crate holds
/// no UI strings.
#[derive(Clone)]
pub struct TrayText {
    /// The Open item.
    pub open: String,
    /// The Quit item.
    pub quit: String,
    /// The tooltip with nothing unread.
    pub tooltip: String,
    /// The tooltip for a count of unread messages (at most
    /// [`MAX_COUNTED_UNREAD`]) and whether more are unread.
    pub tooltip_unread: Arc<dyn Fn(u32, bool) -> String + Send + Sync>,
}

impl fmt::Debug for TrayText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TrayText")
            .field("open", &self.open)
            .field("quit", &self.quit)
            .field("tooltip", &self.tooltip)
            .finish_non_exhaustive()
    }
}

/// One menu item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayItem {
    /// What a click sends.
    pub command: TrayCommand,
    /// The label.
    pub label: String,
}

/// The menu and tooltip to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenu {
    /// Items, top to bottom.
    pub items: Vec<TrayItem>,
    /// The tooltip.
    pub tooltip: String,
    /// The unread badge label ([`crate::badge_label`]); while there is one
    /// the icon carries a red dot and, where the tray host shows text
    /// beside it, the label.
    pub badge: Option<String>,
}

/// The tray's state. Voice and status items join when their lanes land.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrayModel {
    unread: u32,
}

impl TrayModel {
    /// The unread count shown.
    pub fn unread(&self) -> u32 {
        self.unread
    }

    /// Sets the unread count; returns whether the menu changed.
    pub fn set_unread(&mut self, unread: u32) -> bool {
        let changed = self.unread != unread;
        self.unread = unread;
        changed
    }

    /// The menu to draw, worded by `text`.
    pub fn menu(&self, text: &TrayText) -> TrayMenu {
        let tooltip = match self.unread {
            0 => text.tooltip.clone(),
            n => (text.tooltip_unread)(n.min(MAX_COUNTED_UNREAD), n > MAX_COUNTED_UNREAD),
        };
        TrayMenu {
            items: vec![
                TrayItem {
                    command: TrayCommand::Open,
                    label: text.open.clone(),
                },
                TrayItem {
                    command: TrayCommand::Quit,
                    label: text.quit.clone(),
                },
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
            entries: self
                .items
                .iter()
                .map(|item| TrayEntry {
                    action: match item.command {
                        TrayCommand::Open => TrayAction::Open,
                        TrayCommand::Quit => TrayAction::Quit,
                    },
                    label: item.label.clone(),
                })
                .collect(),
        }
    }
}

/// What a tray event asks of the app.
fn event_for(event: TrayEvent) -> PlatformEvent {
    match event {
        TrayEvent::Action(TrayAction::Open) => PlatformEvent::Tray(TrayCommand::Open),
        TrayEvent::Action(TrayAction::Quit) => PlatformEvent::Tray(TrayCommand::Quit),
        TrayEvent::Shown(shown) => PlatformEvent::TrayShown(shown),
    }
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
            events.offer(event_for(e));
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
            open: "Open".into(),
            quit: "Quit".into(),
            tooltip: "App".into(),
            tooltip_unread: Arc::new(|n, more| {
                format!("App: {n}{} unread", if more { "+" } else { "" })
            }),
        }
    }

    #[test]
    fn tray_events_become_platform_events_and_the_menu_maps_to_os_entries() {
        assert_eq!(
            event_for(TrayEvent::Action(TrayAction::Quit)),
            PlatformEvent::Tray(TrayCommand::Quit)
        );
        assert_eq!(
            event_for(TrayEvent::Shown(false)),
            PlatformEvent::TrayShown(false)
        );
        let dotted = TrayIcon {
            width: 1,
            height: 1,
            rgba: vec![1, 2, 3, 4],
        };
        let state = TrayModel::default().menu(&text()).state(&dotted);
        assert_eq!(state.tooltip, "App");
        assert_eq!((state.icon, state.label), (None, None), "no unread: no dot");
        assert_eq!(
            state.entries,
            [
                TrayEntry {
                    action: TrayAction::Open,
                    label: "Open".into()
                },
                TrayEntry {
                    action: TrayAction::Quit,
                    label: "Quit".into()
                },
            ]
        );
    }

    #[test]
    fn the_menu_opens_and_quits_and_the_tooltip_counts_unread() {
        let dotted = TrayIcon {
            width: 1,
            height: 1,
            rgba: vec![1, 2, 3, 4],
        };
        let mut m = TrayModel::default();
        let menu = m.menu(&text());
        assert_eq!(
            menu.items.iter().map(|i| i.command).collect::<Vec<_>>(),
            [TrayCommand::Open, TrayCommand::Quit]
        );
        assert_eq!(menu.tooltip, "App");
        assert!(m.set_unread(3));
        assert!(!m.set_unread(3));
        assert_eq!(m.menu(&text()).tooltip, "App: 3 unread");
        m.set_unread(500);
        assert_eq!(m.menu(&text()).tooltip, "App: 99+ unread");
        let state = m.menu(&text()).state(&dotted);
        assert_eq!(state.icon, Some(dotted), "unread: the dot");
        assert_eq!(state.label.as_deref(), Some("9+"));
    }
}
