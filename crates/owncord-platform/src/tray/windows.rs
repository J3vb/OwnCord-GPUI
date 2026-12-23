//! Windows tray: `tray-icon` on the UI thread (design note section 4). Its
//! hidden window needs a thread that pumps messages, which GPUI's does, and
//! it adds the icon again when Explorer restarts (`TaskbarCreated`).

use std::sync::atomic::{AtomicBool, Ordering};

use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon as OsIcon, TrayIconBuilder, TrayIconEvent,
};

use super::{TrayAction, TrayEvent, TrayHandler, TrayIcon, TrayState};

const OPEN_ID: &str = "owncord.open";
const QUIT_ID: &str = "owncord.quit";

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
            if let Some(action) = click_action(&event, &doubled) {
                on_click(TrayEvent::Action(action));
            }
        }));
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            if let Some(action) = menu_action(event.id()) {
                handler(TrayEvent::Action(action));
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
        })
    }

    /// Replaces the tooltip, menu and icon (`state.icon`, else the starting one).
    ///
    /// # Errors
    ///
    /// When Windows refuses the change.
    pub fn update(&self, state: &TrayState) -> Result<(), TrayError> {
        let shown = state.icon.as_ref().unwrap_or(&self.base);
        let image = Icon::from_rgba(shown.rgba.clone(), shown.width, shown.height)
            .map_err(|_| TrayError::BadIcon)?;
        self.icon
            .set_icon(Some(image))
            .map_err(|e| TrayError::Unavailable(e.to_string()))?;
        self.icon
            .set_tooltip(Some(&state.tooltip))
            .map_err(|e| TrayError::Unavailable(e.to_string()))?;
        self.icon.set_menu(Some(Box::new(menu(state)?)));
        Ok(())
    }
}

fn menu(state: &TrayState) -> Result<Menu, TrayError> {
    let menu = Menu::new();
    for entry in &state.entries {
        let id = match entry.action {
            TrayAction::Open => OPEN_ID,
            TrayAction::Quit => QUIT_ID,
        };
        menu.append(&MenuItem::with_id(
            id,
            accelerator_safe(&entry.label),
            true,
            None,
        ))
        .map_err(|e| TrayError::Unavailable(e.to_string()))?;
    }
    Ok(menu)
}

/// Win32 menus read `&` as an accelerator marker; a literal one is doubled.
fn accelerator_safe(label: &str) -> String {
    label.replace('&', "&&")
}

fn menu_action(id: &MenuId) -> Option<TrayAction> {
    match id.as_ref() {
        OPEN_ID => Some(TrayAction::Open),
        QUIT_ID => Some(TrayAction::Quit),
        _ => None,
    }
}

/// A left click (on release) on the icon opens; the right click shows the
/// menu. The second release of a double click is not another click: it
/// would hide the window again.
fn click_action(event: &TrayIconEvent, doubled: &AtomicBool) -> Option<TrayAction> {
    match event {
        TrayIconEvent::DoubleClick {
            button: MouseButton::Left,
            ..
        } => {
            doubled.store(true, Ordering::Relaxed);
            None
        }
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } => (!doubled.swap(false, Ordering::Relaxed)).then_some(TrayAction::Open),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use tray_icon::TrayIconId;

    use super::*;

    #[test]
    fn menu_ids_map_to_actions_and_labels_keep_their_ampersands() {
        assert_eq!(menu_action(&MenuId::new(OPEN_ID)), Some(TrayAction::Open));
        assert_eq!(menu_action(&MenuId::new(QUIT_ID)), Some(TrayAction::Quit));
        assert_eq!(menu_action(&MenuId::new("other")), None);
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
            .map(|e| click_action(e, &doubled).is_some())
            .into();
        assert_eq!(opened, [true, false, false, true]);
    }
}
