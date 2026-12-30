//! Windows tray: `tray-icon` on the UI thread (design note section 4). Its
//! hidden window needs a thread that pumps messages, which GPUI's does, and
//! it adds the icon again when Explorer restarts (`TaskbarCreated`).

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};

use tray_icon::menu::{IsMenuItem, Menu, MenuEvent, MenuId, MenuItem, Submenu};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon as OsIcon, TrayIconBuilder, TrayIconEvent,
};

use super::{TrayEntry, TrayEntryKind, TrayEvent, TrayHandler, TrayIcon, TrayState};

/// What a menu id starts with; the entry's number follows.
const ID_PREFIX: &str = "owncord.";

/// Why no tray icon could be shown.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TrayError {
    /// Windows refused the icon or the menu.
    #[error("no tray icon: {0}")]
    Unavailable(String),
    /// The icon's byte length does not match its size.
    #[error("the tray icon's size does not match its data")]
    BadIcon,
}

/// The tray icon while it lives; dropping it removes the icon. Not `Send`:
/// it stays on the thread that made it.
pub struct WindowsTray {
    icon: OsIcon,
    /// The starting icon, shown again when a state has none.
    base: TrayIcon,
    /// What it shows now. Each part that is set waits for Explorer, on the
    /// thread that draws the window.
    shown: RefCell<TrayState>,
}

impl std::fmt::Debug for WindowsTray {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WindowsTray")
    }
}

impl WindowsTray {
    /// Adds the icon. Call on the UI thread, once per process: the click
    /// and menu handlers are process-wide.
    ///
    /// # Errors
    ///
    /// When Windows refuses the icon or the icon is malformed.
    pub fn create(
        id: &str,
        icon: &TrayIcon,
        state: &TrayState,
        handler: TrayHandler,
    ) -> Result<Self, TrayError> {
        let image = Icon::from_rgba(icon.rgba.clone(), icon.width, icon.height)
            .map_err(|_| TrayError::BadIcon)?;
        let icon_copy = icon.clone();
        let on_click = handler.clone();
        let doubled = AtomicBool::new(false);
        TrayIconEvent::set_event_handler(Some(move |event| {
            if clicked(&event, &doubled) {
                on_click(TrayEvent::Clicked);
            }
        }));
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            if let Some(number) = number_of(event.id()) {
                handler(TrayEvent::Picked(number));
            }
        })));
        let icon = TrayIconBuilder::new()
            .with_id(id)
            .with_icon(image)
            .with_tooltip(&state.tooltip)
            .with_menu(Box::new(menu(state)?))
            .with_menu_on_left_click(false)
            .build()
            .map_err(|e| TrayError::Unavailable(e.to_string()))?;
        Ok(Self {
            icon,
            base: icon_copy,
            shown: RefCell::new(TrayState {
                icon: None,
                ..state.clone()
            }),
        })
    }

    /// Shows `state` (`state.icon`, else the starting icon): the parts that
    /// changed, and one that Windows refused before.
    ///
    /// # Errors
    ///
    /// When Windows refuses the change.
    pub fn update(&self, state: &TrayState) -> Result<(), TrayError> {
        let mut shown = self.shown.borrow_mut();
        if shown.icon != state.icon {
            let new = state.icon.as_ref().unwrap_or(&self.base);
            let image = Icon::from_rgba(new.rgba.clone(), new.width, new.height)
                .map_err(|_| TrayError::BadIcon)?;
            self.icon
                .set_icon(Some(image))
                .map_err(|e| TrayError::Unavailable(e.to_string()))?;
            shown.icon.clone_from(&state.icon);
        }
        if shown.tooltip != state.tooltip {
            self.icon
                .set_tooltip(Some(&state.tooltip))
                .map_err(|e| TrayError::Unavailable(e.to_string()))?;
            shown.tooltip.clone_from(&state.tooltip);
        }
        if shown.entries != state.entries {
            self.icon.set_menu(Some(Box::new(menu(state)?)));
            shown.entries.clone_from(&state.entries);
        }
        Ok(())
    }
}

fn menu(state: &TrayState) -> Result<Menu, TrayError> {
    let menu = Menu::new();
    for entry in &state.entries {
        menu.append(&*menu_item(entry)?)
            .map_err(|e| TrayError::Unavailable(e.to_string()))?;
    }
    Ok(menu)
}

fn menu_item(entry: &TrayEntry) -> Result<Box<dyn IsMenuItem>, TrayError> {
    let label = accelerator_safe(&entry.label);
    match &entry.kind {
        TrayEntryKind::Pick(number) => Ok(Box::new(MenuItem::with_id(
            menu_id(*number),
            label,
            entry.enabled,
            None,
        ))),
        TrayEntryKind::Menu(entries) => {
            let menu = Submenu::new(label, entry.enabled);
            for entry in entries {
                menu.append(&*menu_item(entry)?)
                    .map_err(|e| TrayError::Unavailable(e.to_string()))?;
            }
            Ok(Box::new(menu))
        }
    }
}

/// Win32 menus read `&` as an accelerator marker; a literal one is doubled.
fn accelerator_safe(label: &str) -> String {
    label.replace('&', "&&")
}

fn menu_id(number: u8) -> String {
    format!("{ID_PREFIX}{number}")
}

fn number_of(id: &MenuId) -> Option<u8> {
    id.as_ref().strip_prefix(ID_PREFIX)?.parse().ok()
}

/// A left click (on release) on the icon counts; the right click shows the
/// menu. The second release of a double click is not another click: it
/// would hide the window again.
fn clicked(event: &TrayIconEvent, doubled: &AtomicBool) -> bool {
    match event {
        TrayIconEvent::DoubleClick {
            button: MouseButton::Left,
            ..
        } => {
            doubled.store(true, Ordering::Relaxed);
            false
        }
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } => !doubled.swap(false, Ordering::Relaxed),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use tray_icon::TrayIconId;

    use super::*;

    #[test]
    fn menu_ids_keep_their_number_and_labels_their_ampersands() {
        assert_eq!(number_of(&MenuId::new(menu_id(0))), Some(0));
        assert_eq!(number_of(&MenuId::new(menu_id(255))), Some(255));
        assert_eq!(number_of(&MenuId::new("other")), None);
        assert_eq!(number_of(&MenuId::new("7")), None, "not one of ours");
        assert_eq!(accelerator_safe("Show & Hide"), "Show && Hide");
    }

    /// Windows sends release, double click, release: one toggle, not two.
    #[test]
    fn a_double_click_toggles_once() {
        let doubled = AtomicBool::new(false);
        let release = TrayIconEvent::Click {
            id: TrayIconId::new("t"),
            position: Default::default(),
            rect: Default::default(),
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
        };
        let double = TrayIconEvent::DoubleClick {
            id: TrayIconId::new("t"),
            position: Default::default(),
            rect: Default::default(),
            button: MouseButton::Left,
        };
        let opened: Vec<_> = [&release, &double, &release, &release]
            .map(|e| clicked(e, &doubled))
            .into();
        assert_eq!(opened, [true, false, false, true]);
    }
}
