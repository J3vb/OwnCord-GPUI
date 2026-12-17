//! The tray model (design note `docs/architecture-notes/platform.md`
//! section 4): what the tray shows, independent of how the OS draws it.
//! `owncord-platform::tray` draws a [`TrayMenu`] and reports clicks as
//! `TrayCommand`s.

use std::fmt;
use std::sync::Arc;

use crate::event::TrayCommand;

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
}

/// The tray's state. Voice and status items join when their lanes land.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrayModel {
    unread: u32,
}

impl TrayModel {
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
    fn the_menu_opens_and_quits_and_the_tooltip_counts_unread() {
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
    }
}
