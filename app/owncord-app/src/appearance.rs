//! The theme follows the `appearance.theme` setting and, for "system", the
//! OS light or dark mode (D-142).

use std::sync::Arc;

use gpui::{App, Global, Window, WindowAppearance};
use owncord_client::settings::registry;
use owncord_client::{SettingGroup, SettingsStore};
use owncord_ui::{Theme, ThemeTokens};

struct ThemeSetting(Arc<SettingsStore>);

impl Global for ThemeSetting {}

/// Installs the theme the setting asks for now and again on every change.
pub fn follow(store: Arc<SettingsStore>, cx: &mut App) {
    let mut rx = store.subscribe(SettingGroup::Appearance);
    cx.set_global(ThemeSetting(store));
    apply(cx);
    cx.spawn(async move |cx| {
        while rx.changed().await.is_ok() {
            cx.update(apply);
        }
    })
    .detach();
}

/// Follows the OS light or dark mode through `window` (the main window).
pub fn follow_os(window: &mut Window) {
    window.observe_window_appearance(|_, cx| apply(cx)).detach();
}

/// The tokens for the current setting; a theme that is already in place is
/// not installed again.
fn apply(cx: &mut App) {
    let Some(ThemeSetting(store)) = cx.try_global::<ThemeSetting>() else {
        return;
    };
    let value = store
        .get(registry::THEME)
        .and_then(|v| v.as_text().map(str::to_owned))
        .unwrap_or_default();
    let os_dark = !matches!(
        cx.window_appearance(),
        WindowAppearance::Light | WindowAppearance::VibrantLight
    );
    let tokens = ThemeTokens::for_setting(&value, os_dark);
    if Theme::of(cx).name == tokens.name {
        return;
    }
    Theme::install(tokens, cx);
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::SettingValue;

    #[gpui::test]
    async fn the_theme_follows_the_setting(cx: &mut gpui::TestAppContext) {
        owncord_ui::testing::init(cx);
        let store = Arc::new(SettingsStore::new());
        cx.update(|cx| follow(Arc::clone(&store), cx));
        assert_eq!(cx.update(|cx| Theme::of(cx).name), "gunmetal");
        store
            .set(registry::THEME, SettingValue::Text(Arc::from("midnight")))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| Theme::of(cx).name), "midnight");
        store
            .set(registry::THEME, SettingValue::Text(Arc::from("system")))
            .unwrap();
        cx.run_until_parked();
        let name = cx.update(|cx| Theme::of(cx).name);
        assert!(name == "dark" || name == "light", "{name}");
    }
}
