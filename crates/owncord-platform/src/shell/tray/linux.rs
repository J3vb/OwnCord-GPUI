//! Linux tray: a StatusNotifierItem through `ksni`, on its own executor
//! thread (G-263: used directly, not through `tray-icon`, so a missing tray
//! host is reported instead of assumed away).

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use ksni::TrayMethods as _;
use ksni::menu::{MenuItem, StandardItem, SubMenu};

use super::{TrayEntry, TrayEntryKind, TrayEvent, TrayHandler, TrayIcon, TrayState};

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
    /// `state.icon` converted, when there is one.
    badge_icon: Vec<ksni::Icon>,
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
        if self.badge_icon.is_empty() {
            self.icon.clone()
        } else {
            self.badge_icon.clone()
        }
    }

    fn x_ayatana_label(&self) -> String {
        self.state.label.clone().unwrap_or_default()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.state.tooltip.clone(),
            ..ksni::ToolTip::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        (self.handler)(TrayEvent::Clicked);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        self.state.entries.iter().map(menu_item).collect()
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

fn menu_item(entry: &TrayEntry) -> MenuItem<Item> {
    let label = mnemonic_safe(&entry.label);
    match &entry.kind {
        TrayEntryKind::Pick(number) => {
            let number = *number;
            StandardItem {
                label,
                enabled: entry.enabled,
                activate: Box::new(move |item: &mut Item| {
                    (item.handler)(TrayEvent::Picked(number));
                }),
                ..StandardItem::default()
            }
            .into()
        }
        TrayEntryKind::Menu(entries) => SubMenu {
            label,
            enabled: entry.enabled,
            submenu: entries.iter().map(menu_item).collect(),
            ..SubMenu::default()
        }
        .into(),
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

/// The state's replacement icon, converted; empty when it has none or it
/// is malformed (the starting icon shows then).
fn badge_icon(state: &TrayState) -> Vec<ksni::Icon> {
    state
        .icon
        .as_ref()
        .and_then(|icon| argb(icon).ok())
        .into_iter()
        .collect()
}

/// The newest state asked for. Updates apply this, not the state they were
/// made with, so tasks that run out of order still end on the newest.
#[derive(Debug, Default)]
struct Latest(Mutex<TrayState>);

impl Latest {
    fn set(&self, state: TrayState) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = state;
    }

    fn get(&self) -> TrayState {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Records `state` as the newest and returns the work that applies the
/// newest recorded state (not necessarily `state`) through `apply`.
fn record_then_apply<A, F>(
    latest: &Arc<Latest>,
    state: TrayState,
    apply: A,
) -> impl Future<Output = bool> + Send + 'static
where
    A: FnOnce(TrayState) -> F + Send + 'static,
    F: Future<Output = bool> + Send,
{
    latest.set(state);
    let latest = Arc::clone(latest);
    async move { apply(latest.get()).await }
}

/// The tray icon while it lives; dropping it removes the icon.
pub struct LinuxTray {
    handle: ksni::Handle<Item>,
    latest: Arc<Latest>,
}

impl std::fmt::Debug for LinuxTray {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LinuxTray")
    }
}

impl LinuxTray {
    /// Registers the icon with the desktop's tray host. Without one yet, the
    /// icon reports [`TrayEvent::Shown`]`(false)` and registers when a host
    /// appears.
    ///
    /// # Errors
    ///
    /// When there is no session bus, or the icon is malformed. The app then
    /// runs without a tray (closing the window quits, D-42).
    pub async fn spawn(
        id: &str,
        title: &str,
        icon: &TrayIcon,
        state: TrayState,
        handler: TrayHandler,
    ) -> Result<Self, TrayError> {
        let latest = Arc::new(Latest(Mutex::new(state.clone())));
        let item = Item {
            id: id.to_owned(),
            title: title.to_owned(),
            icon: vec![argb(icon)?],
            badge_icon: badge_icon(&state),
            state,
            handler,
        };
        let handle = item
            .assume_sni_available(true)
            .spawn()
            .await
            .map_err(|e| TrayError::Unavailable(e.to_string()))?;
        Ok(Self { handle, latest })
    }

    /// Replaces the tooltip and menu. Returns at once with the work to run
    /// on any executor (so the UI thread never waits on D-Bus); the work
    /// applies the newest state asked for, so two updates that run out of
    /// order still end on the newer one. Its result is `false` when the
    /// tray has ended.
    pub fn update_later(&self, state: TrayState) -> impl Future<Output = bool> + Send + 'static {
        let handle = self.handle.clone();
        record_then_apply(&self.latest, state, move |newest| async move {
            handle
                .update(move |item| {
                    item.badge_icon = badge_icon(&newest);
                    item.state = newest;
                })
                .await
                .is_some()
        })
    }
}

impl Drop for LinuxTray {
    fn drop(&mut self) {
        drop(self.handle.shutdown());
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;

    fn state(tooltip: &str) -> TrayState {
        TrayState {
            tooltip: tooltip.to_owned(),
            ..TrayState::default()
        }
    }

    #[tokio::test]
    async fn an_earlier_update_that_runs_last_still_applies_the_newest_state() {
        let latest = Arc::new(Latest::default());
        let applied = Arc::new(Mutex::new(Vec::new()));
        let task = |tooltip: &str| {
            let applied = Arc::clone(&applied);
            record_then_apply(&latest, state(tooltip), move |newest| async move {
                applied.lock().unwrap().push(newest.tooltip);
                true
            })
        };
        let a = task("A");
        let b = task("B");
        // B runs first, then A: both show B.
        assert!(b.await);
        assert!(a.await);
        assert_eq!(*applied.lock().unwrap(), ["B", "B"]);
    }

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
