//! The theme follows the appearance settings and, for "system", the OS
//! light or dark mode (D-142, D-220). Text size, contrast, link underlines,
//! role colours and saturation change the theme's tokens; motion is the
//! kit's own switch.

use std::sync::Arc;

use gpui::{App, Context, Global, Task, Window, WindowAppearance};
use owncord_client::settings::registry;
use owncord_client::{SettingGroup, SettingValue, SettingsStore};
use owncord_services::{ThemeDesk, follow_settings, themes};
use owncord_ui::theme::{Adjust, BASE_TEXT_PX, Density};
use owncord_ui::{Theme, ThemeTokens};

struct ThemeSetting(Arc<SettingsStore>);

impl Global for ThemeSetting {}

/// Installs the theme the settings ask for now and, while the returned task
/// lives, again on every change; a theme the user made goes before it.
pub fn follow(store: Arc<SettingsStore>, cx: &mut App) -> Task<()> {
    crate::window::zoom::init(&store, cx);
    cx.set_global(ThemeSetting(Arc::clone(&store)));
    if let Some(desk) = ThemeDesk::get(cx) {
        cx.observe(&desk, |_, cx| apply(cx)).detach();
    }
    follow_settings(&store, SettingGroup::Appearance, cx, |_, cx| apply(cx))
}

/// Follows the OS light or dark mode through `window` (the main window),
/// draws it at the zoom level, and reads the OS motion switch again when the user comes back to it
/// (Windows tells nobody about that change, G-580). `cx` is the view that
/// lives as long as the window.
pub fn follow_os<T: 'static>(window: &mut Window, cx: &mut Context<T>) {
    if let Some(ThemeSetting(store)) = cx.try_global::<ThemeSetting>() {
        let store = Arc::clone(store);
        crate::window::zoom::apply(&store, window, cx);
    }
    window.observe_window_appearance(|_, cx| apply(cx)).detach();
    cx.observe_window_activation(window, |_, window, cx| {
        if window.is_window_active() {
            apply_motion(cx);
        }
    })
    .detach();
}

/// The tokens for the current settings; a theme that is already in place is
/// not installed again.
fn apply(cx: &mut App) {
    apply_motion(cx);
    let Some(ThemeSetting(store)) = cx.try_global::<ThemeSetting>() else {
        return;
    };
    let value = store
        .get(registry::THEME)
        .and_then(|v| v.as_text().map(str::to_owned))
        .unwrap_or_default();
    let adjust = adjust(store);
    let store = Arc::clone(store);
    for window in cx.windows() {
        // A window that is being drawn now has its level already.
        window
            .update(cx, |_, window, cx| {
                crate::window::zoom::apply(&store, window, cx);
            })
            .ok();
    }
    let os_dark = !matches!(
        cx.window_appearance(),
        WindowAppearance::Light | WindowAppearance::VibrantLight
    );
    let own = ThemeDesk::get(cx).and_then(|d| d.read(cx).store().active());
    let tokens = own
        .map_or_else(
            || ThemeTokens::for_setting(&value, os_dark),
            |theme| themes::tokens(&theme),
        )
        .adjusted(adjust)
        .for_screen(cx);
    if *Theme::of(cx) == tokens {
        return;
    }
    Theme::install(tokens, cx);
    cx.refresh_windows();
}

fn on(store: &SettingsStore, key: &str) -> bool {
    store
        .get(key)
        .as_ref()
        .and_then(SettingValue::as_bool)
        .unwrap_or(false)
}

fn adjust(store: &SettingsStore) -> Adjust {
    let number = |key, unset| {
        store
            .get(key)
            .as_ref()
            .and_then(SettingValue::as_int)
            .unwrap_or(unset)
    };
    let word = |key| {
        store
            .get(key)
            .and_then(|v| v.as_text().map(str::to_owned))
            .unwrap_or_default()
    };
    Adjust {
        accent: word(registry::ACCENT)
            .strip_prefix('#')
            .and_then(|hex| u32::from_str_radix(hex, 16).ok()),
        density: match word(registry::DENSITY).as_str() {
            "compact" => Density::Compact,
            "cosy" => Density::Cosy,
            _ => Density::Log,
        },
        text_px: Adjust::text_size(
            number(registry::FONT_SIZE, BASE_TEXT_PX),
            on(store, registry::LARGE_FONT),
        ),
        high_contrast: on(store, registry::HIGH_CONTRAST),
        underline_links: on(store, registry::UNDERLINE_LINKS),
        role_colors: on(store, registry::ROLE_COLORS),
        saturation: number(registry::SATURATION, 100),
    }
}

fn apply_motion(cx: &mut App) {
    let Some(ThemeSetting(store)) = cx.try_global::<ThemeSetting>() else {
        return;
    };
    let (reduce, sync) = (
        on(store, registry::REDUCED_MOTION),
        on(store, registry::SYNC_OS_MOTION),
    );
    let before = cx.reduce_motion();
    owncord_ui::kit::set_motion(reduce, sync, cx);
    if cx.reduce_motion() != before {
        cx.refresh_windows();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    async fn the_theme_follows_the_setting(cx: &mut gpui::TestAppContext) {
        owncord_ui::testing::init(cx);
        let store = Arc::new(SettingsStore::new());
        cx.update(|cx| follow(Arc::clone(&store), cx)).detach();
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

    /// A theme of the user's own goes before the setting, keeps the
    /// accessibility settings, and the key turns it off from anywhere.
    #[gpui::test]
    async fn an_own_theme_shows_until_the_key(cx: &mut gpui::TestAppContext) {
        use owncord_client::themes::{SavedTheme, ThemeStore};
        owncord_ui::testing::init(cx);
        let themes = Arc::new(ThemeStore::default());
        let store = Arc::new(SettingsStore::new());
        cx.update(|cx| {
            owncord_services::init_themes(Arc::clone(&themes), cx);
            crate::follow::theme_keep::init(cx);
            follow(Arc::clone(&store), cx).detach();
        });
        let id = themes
            .save(SavedTheme {
                name: "Paper".into(),
                base: "light".into(),
                colors: [("bg-primary".into(), "#f7f0e3".into())].into(),
                ..SavedTheme::default()
            })
            .unwrap();
        store
            .set(registry::LARGE_FONT, SettingValue::Bool(true))
            .unwrap();
        let (_, vcx) = cx.add_window_view(|_, cx| crate::follow::theme_keep::KeepTheme::view(cx));
        vcx.update(|_, cx| {
            let desk = ThemeDesk::get(cx).unwrap();
            desk.update(cx, |d, cx| d.start(&id, cx));
        });
        vcx.run_until_parked();
        let shown = |vcx: &mut gpui::VisualTestContext| vcx.update(|_, cx| *Theme::of(cx));
        let own = shown(vcx);
        assert_eq!(own.name, owncord_ui::theme::OWN_THEME);
        assert_eq!(owncord_ui::theme::to_hex(own.colors.bg_primary), "#f7f0e3");
        assert_eq!(own.adjust.text_px, 18);
        assert!(vcx.debug_bounds("theme-keep").is_some());
        // "Keep theme" has the focus.
        vcx.simulate_keystrokes("enter");
        // A click by key comes when the key goes up.
        let keystroke = gpui::Keystroke::parse("enter").unwrap();
        vcx.simulate_event(gpui::KeyUpEvent { keystroke });
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("theme-keep").is_none());
        assert!(themes.active().is_some() && !themes.on_trial());
        vcx.simulate_keystrokes("ctrl-shift-backspace");
        vcx.run_until_parked();
        assert_eq!(shown(vcx).name, "gunmetal");
        assert!(themes.active().is_none());
    }

    /// Two settings changed while the last theme is still being applied
    /// both land, and a theme change keeps the accessibility settings.
    #[gpui::test]
    async fn accessibility_settings_outlive_a_theme_change(cx: &mut gpui::TestAppContext) {
        owncord_ui::testing::init(cx);
        let store = Arc::new(SettingsStore::new());
        cx.update(|cx| follow(Arc::clone(&store), cx)).detach();
        store
            .set(registry::LARGE_FONT, SettingValue::Bool(true))
            .unwrap();
        store
            .set(registry::HIGH_CONTRAST, SettingValue::Bool(true))
            .unwrap();
        cx.run_until_parked();
        store
            .set(registry::THEME, SettingValue::Text(Arc::from("light")))
            .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let t = Theme::of(cx);
            assert_eq!((t.name, t.adjust.text_px), ("light", 18));
            assert_eq!(t.text.lg, gpui::px(18.));
            assert!(t.adjust.high_contrast);
        });
        store
            .set(registry::LARGE_FONT, SettingValue::Bool(false))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| Theme::of(cx).text.lg), gpui::px(16.));
    }

    /// The accent and the density reach the theme, and an accent cleared
    /// gives the theme its own back.
    #[gpui::test]
    async fn accent_and_density_reach_the_theme(cx: &mut gpui::TestAppContext) {
        owncord_ui::testing::init(cx);
        let store = Arc::new(SettingsStore::new());
        cx.update(|cx| follow(Arc::clone(&store), cx)).detach();
        let own = cx.update(|cx| Theme::of(cx).colors.accent);
        let set = |key: &str, v: &str| store.set(key, SettingValue::Text(Arc::from(v))).unwrap();
        set(registry::ACCENT, "#57f287");
        set(registry::DENSITY, "compact");
        cx.run_until_parked();
        cx.update(|cx| {
            let t = Theme::of(cx);
            assert_eq!(t.colors.accent, gpui::rgb(0x57f287).into());
            assert_eq!(t.adjust.density, Density::Compact);
        });
        set(registry::ACCENT, "");
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| Theme::of(cx).colors.accent), own);
    }

    /// D-598: a new install shows Log, and who chose another density keeps it.
    #[gpui::test]
    async fn log_is_the_density_until_another_is_chosen(cx: &mut gpui::TestAppContext) {
        owncord_ui::testing::init(cx);
        let store = Arc::new(SettingsStore::new());
        cx.update(|cx| follow(Arc::clone(&store), cx)).detach();
        cx.run_until_parked();
        let density = |cx: &mut gpui::TestAppContext| cx.update(|cx| Theme::of(cx).adjust.density);
        assert_eq!(density(cx), Density::Log);
        for (stored, shown) in [("cosy", Density::Cosy), ("compact", Density::Compact)] {
            let value = SettingValue::Text(Arc::from(stored));
            store.set(registry::DENSITY, value).unwrap();
            cx.run_until_parked();
            assert_eq!(density(cx), shown);
        }
    }

    /// Reduce motion works with "Sync with OS" on or off, and turning it
    /// off gives motion back.
    #[gpui::test]
    async fn reduce_motion_sets_the_flag_every_animation_reads(cx: &mut gpui::TestAppContext) {
        owncord_ui::testing::init(cx);
        let store = Arc::new(SettingsStore::new());
        cx.update(|cx| follow(Arc::clone(&store), cx)).detach();
        let set = |key: &str, value| store.set(key, SettingValue::Bool(value)).unwrap();
        for sync in [false, true] {
            set(registry::SYNC_OS_MOTION, sync);
            set(registry::REDUCED_MOTION, true);
            cx.run_until_parked();
            assert!(cx.update(|cx| cx.reduce_motion()));
            set(registry::SYNC_OS_MOTION, false);
            set(registry::REDUCED_MOTION, false);
            cx.run_until_parked();
            assert!(!cx.update(|cx| cx.reduce_motion()));
        }
    }
}
