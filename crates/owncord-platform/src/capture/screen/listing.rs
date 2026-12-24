//! Which windows can be shared: what Alt-Tab shows, without this app's own.
//! After J3vb/OwnCord `Client/src-tauri/src/windows_capture/sources.rs`
//! (AGPL-3.0).

/// What Windows says about a top-level window.
#[derive(Debug, Clone, Default)]
pub(super) struct Facts {
    pub(super) process: u32,
    pub(super) title: String,
    pub(super) class: String,
    pub(super) visible: bool,
    /// Windows hides it: on another desktop, or a suspended app.
    pub(super) cloaked: bool,
    pub(super) tool: bool,
    pub(super) app: bool,
    pub(super) owned: bool,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) minimised: bool,
}

/// Parts of Windows that look like apps.
const NOT_APPS: [&str; 7] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
    "Windows.Internal.Shell.TabProxyWindow",
    "XamlExplorerHostIslandWindow",
];

/// Whether the window can be shared; `own` is this process.
pub(super) fn shareable(window: &Facts, own: u32) -> bool {
    window.visible
        && !window.cloaked
        && !window.title.trim().is_empty()
        && window.process != own
        && (window.app || !(window.tool || window.owned))
        && !NOT_APPS.contains(&window.class.as_str())
        // A minimised one has a tiny size.
        && (window.minimised || (window.width > 1 && window.height > 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_windows_of_other_apps_are_listed() {
        let app = Facts {
            process: 5,
            title: "Notepad".into(),
            class: "Notepad".into(),
            visible: true,
            width: 800,
            height: 600,
            ..Facts::default()
        };
        assert!(shareable(&app, 7));
        let with = |change: fn(&mut Facts)| {
            let mut window = app.clone();
            change(&mut window);
            shareable(&window, 7)
        };
        assert!(!with(|w| w.process = 7), "our own");
        assert!(!with(|w| w.visible = false));
        assert!(!with(|w| w.cloaked = true));
        assert!(!with(|w| w.title = "  ".into()));
        assert!(!with(|w| w.class = "Progman".into()));
        assert!(!with(|w| w.width = 0));
        assert!(!with(|w| w.tool = true));
        assert!(!with(|w| w.owned = true));
        assert!(with(|w| (w.owned, w.app) = (true, true)));
        assert!(with(|w| (w.width, w.minimised) = (0, true)));
    }
}
