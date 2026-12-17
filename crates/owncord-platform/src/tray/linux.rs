//! Linux tray: a StatusNotifierItem through `ksni`, on its own executor
//! thread (G-263: used directly, not through `tray-icon`, so a missing tray
//! host is reported instead of assumed away).

use ksni::TrayMethods as _;
use ksni::menu::{MenuItem, StandardItem};

use super::{TrayAction, TrayEvent, TrayHandler, TrayIcon, TrayState};

/// Why no tray icon could be shown.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TrayError {
    /// No session bus, or no tray host (StatusNotifierWatcher) on it.
    #[error("no tray is available: {0}")]
    Unavailable(String),
    /// The icon's byte length does not match its size.
    #[error("the tray icon's size does not match its data")]
    BadIcon,
}

struct Item {
    id: String,
    title: String,
    icon: Vec<ksni::Icon>,
    state: TrayState,
    handler: TrayHandler,
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        self.id.clone()
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icon.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.state.tooltip.clone(),
            ..ksni::ToolTip::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        (self.handler)(TrayEvent::Action(TrayAction::Open));
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        self.state
            .entries
            .iter()
            .map(|entry| {
                let action = entry.action;
                StandardItem {
                    label: mnemonic_safe(&entry.label),
                    activate: Box::new(move |item: &mut Self| {
                        (item.handler)(TrayEvent::Action(action));
                    }),
                    ..StandardItem::default()
                }
                .into()
            })
            .collect()
    }

    fn watcher_online(&self) {
        (self.handler)(TrayEvent::Shown(true));
    }

    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        (self.handler)(TrayEvent::Shown(false));
        // Keep the item so it registers again when the tray comes back.
        true
    }
}

/// D-Bus menus read `_` as a mnemonic marker; a literal one is doubled.
fn mnemonic_safe(label: &str) -> String {
    label.replace('_', "__")
}

/// RGBA8 to the ARGB32 (network byte order) StatusNotifierItem expects.
fn argb(icon: &TrayIcon) -> Result<ksni::Icon, TrayError> {
    let pixels = usize::try_from(u64::from(icon.width) * u64::from(icon.height))
        .map_err(|_| TrayError::BadIcon)?;
    if pixels.checked_mul(4) != Some(icon.rgba.len()) {
        return Err(TrayError::BadIcon);
    }
    let data = icon
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, a]| [a, r, g, b])
        .collect();
    Ok(ksni::Icon {
        width: i32::try_from(icon.width).map_err(|_| TrayError::BadIcon)?,
        height: i32::try_from(icon.height).map_err(|_| TrayError::BadIcon)?,
        data,
    })
}

/// The tray icon while it lives; dropping it removes the icon.
pub struct LinuxTray {
    handle: ksni::Handle<Item>,
}

impl std::fmt::Debug for LinuxTray {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LinuxTray")
    }
}

impl LinuxTray {
    /// Registers the icon with the desktop's tray host.
    ///
    /// # Errors
    ///
    /// When there is no session bus or no tray host, or the icon is
    /// malformed. The app then runs without a tray (closing the window
    /// quits, D-42).
    pub async fn spawn(
        id: &str,
        title: &str,
        icon: &TrayIcon,
        state: TrayState,
        handler: TrayHandler,
    ) -> Result<Self, TrayError> {
        let item = Item {
            id: id.to_owned(),
            title: title.to_owned(),
            icon: vec![argb(icon)?],
            state,
            handler,
        };
        let handle = item
            .spawn()
            .await
            .map_err(|e| TrayError::Unavailable(e.to_string()))?;
        Ok(Self { handle })
    }

    /// Replaces the tooltip and menu; `false` when the tray has ended.
    pub async fn update(&self, state: TrayState) -> bool {
        self.handle
            .update(|item| item.state = state)
            .await
            .is_some()
    }
}

impl Drop for LinuxTray {
    fn drop(&mut self) {
        drop(self.handle.shutdown());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_becomes_argb_and_a_short_buffer_is_refused() {
        let icon = TrayIcon {
            width: 1,
            height: 2,
            rgba: vec![1, 2, 3, 4, 5, 6, 7, 8],
        };
        let out = argb(&icon).unwrap();
        assert_eq!((out.width, out.height), (1, 2));
        assert_eq!(out.data, [4, 1, 2, 3, 8, 5, 6, 7]);
        let short = TrayIcon {
            rgba: vec![0; 7],
            ..icon
        };
        assert!(matches!(argb(&short), Err(TrayError::BadIcon)));
    }

    #[test]
    fn an_underscore_in_a_label_is_not_a_mnemonic() {
        assert_eq!(mnemonic_safe("Open_Cord"), "Open__Cord");
    }
}
