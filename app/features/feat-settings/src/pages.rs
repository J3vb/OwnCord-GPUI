//! The tabs that are built, what each page shows, and the shared section
//! and row look (UI-15: bordered panels with a caps heading strip; a row is
//! a label and an optional description left, the control right).

use std::rc::Rc;

use gpui::{
    AnyElement, App, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::settings::registry;
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::SettingsTab;

/// A tab's label.
pub fn tab_label(tab: SettingsTab) -> Key {
    match tab {
        SettingsTab::Account => Key::TabAccount,
        SettingsTab::PrivacySafety => Key::TabPrivacySafety,
        SettingsTab::MyUploads => Key::TabMyUploads,
        SettingsTab::Appearance => Key::TabAppearance,
        SettingsTab::Accessibility => Key::TabAccessibility,
        SettingsTab::VoiceVideo => Key::TabVoiceVideo,
        SettingsTab::TextImages => Key::TabTextImages,
        SettingsTab::Notifications => Key::TabNotifications,
        SettingsTab::Keybinds => Key::TabKeybinds,
        SettingsTab::StreamerMode => Key::TabStreamerMode,
        SettingsTab::Advanced => Key::TabAdvanced,
        SettingsTab::Logs => Key::TabLogs,
        SettingsTab::About => Key::TabAbout,
    }
}

/// The tabs whose page works, in nav order. A tab joins this list with
/// its page (no dead UI).
pub const BUILT: &[SettingsTab] = &[
    SettingsTab::Account,
    SettingsTab::PrivacySafety,
    SettingsTab::Appearance,
    SettingsTab::VoiceVideo,
    SettingsTab::Notifications,
    SettingsTab::Keybinds,
    SettingsTab::Advanced,
    SettingsTab::About,
];

/// The tab the user bar's settings button opens.
pub const FIRST: SettingsTab = SettingsTab::Account;

/// The settings a page shows, with their labels: the search matches them.
pub fn page_settings(tab: SettingsTab) -> &'static [(&'static str, Key)] {
    match tab {
        SettingsTab::Appearance => &[(registry::THEME, Key::SettingsTheme)],
        SettingsTab::Account => &[
            ("", Key::ProfileHeading),
            ("", Key::ProfileDisplayName),
            ("", Key::ProfileAbout),
            ("", Key::ProfileBannerColour),
        ],
        SettingsTab::Notifications => crate::notifications::SEARCH_LABELS,
        SettingsTab::PrivacySafety => &[
            ("", Key::PrivacyDmHeading),
            ("", Key::PrivacyAllowDms),
            ("", Key::PrivacyRequests),
            ("", Key::PrivacyBlockedHeading),
        ],
        SettingsTab::VoiceVideo => &[
            (registry::INPUT_DEVICE, Key::SettingsInputDevice),
            (registry::OUTPUT_DEVICE, Key::SettingsOutputDevice),
        ],
        SettingsTab::Keybinds => crate::keybinds::SEARCH_LABELS,
        SettingsTab::Advanced => &[("", Key::StorageHeading), ("", Key::ClearImages)],
        _ => &[],
    }
}

/// Whether `tab` matches the search `query` (its name, or the label or
/// search words of a setting on its page). An empty query matches all.
pub fn matches(tab: SettingsTab, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let hit = |s: &str| s.to_lowercase().contains(&q);
    if hit(&Text::new(tab_label(tab)).resolve()) {
        return true;
    }
    page_settings(tab).iter().any(|(key, label)| {
        hit(&Text::new(*label).resolve())
            || registry::find(key).is_some_and(|d| d.keywords.iter().any(|w| hit(w)))
    })
}

/// The theme tiles in the current client's order: each palette, then
/// the one that follows the computer.
pub const THEME_TILES: &[(&str, Key)] = &[
    ("dark", Key::ThemeDark),
    ("neon-glow", Key::ThemeNeonGlow),
    ("midnight", Key::ThemeMidnight),
    ("gunmetal", Key::ThemeGunmetal),
    ("light", Key::ThemeLight),
    ("system", Key::ThemeSystem),
];

/// A bordered section with a caps heading strip.
pub fn section(title: Key, rows: impl IntoIterator<Item = AnyElement>, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let rows: Vec<AnyElement> = rows.into_iter().collect();
    let count = rows.len();
    div()
        .mb(px(14.))
        .border_1()
        .border_color(c.border)
        .rounded(t.radius.sm)
        .bg(c.bg_secondary)
        .child(
            div()
                .min_h(px(34.))
                .px(px(12.))
                .flex()
                .items_center()
                .border_b_1()
                .border_color(c.border)
                .text_size(t.text.xxs)
                .font_weight(FontWeight::BOLD)
                .text_color(c.text_muted)
                .child(Text::new(title).resolve().to_uppercase()),
        )
        .child(
            div()
                .px(px(12.))
                .py(px(4.))
                .children(rows.into_iter().enumerate().map(move |(i, r)| {
                    div()
                        .when(i + 1 < count, |d| d.border_b_1().border_color(c.border))
                        .child(r)
                })),
        )
        .into_any_element()
}

/// A key chip, as the title bar's Esc chip.
pub fn key_chip(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    div()
        .flex_none()
        .px(px(6.))
        .py(px(1.))
        .rounded(t.radius.sm)
        .border_1()
        .border_color(c.border)
        .bg(c.bg_tertiary)
        .text_size(t.text.xxs)
        .text_color(c.text_muted)
        .child(text.into())
        .into_any_element()
}

/// A row's label: app text, or text with a name in it.
pub struct RowLabel(SharedString);

impl From<Key> for RowLabel {
    fn from(key: Key) -> Self {
        Self(Text::new(key).resolve())
    }
}

impl From<SharedString> for RowLabel {
    fn from(text: SharedString) -> Self {
        Self(text)
    }
}

/// A row: label and optional description left, `control` right.
pub fn row(
    label: impl Into<RowLabel>,
    description: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    div()
        .min_h(px(42.))
        .py(px(8.))
        .flex()
        .items_center()
        .gap(t.space.s4)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(t.text.sm)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.text_normal)
                        .child(label.into().0),
                )
                .children(description.map(|d| {
                    div()
                        .mt(px(2.))
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(d)
                })),
        )
        .child(div().flex_none().child(control))
        .into_any_element()
}

/// The options of an On | Off control, on first.
pub const ON_OFF: &[(&str, Key)] = &[("on", Key::SettingOn), ("off", Key::SettingOff)];

/// What a [`segments`] control does with the option picked.
pub type SetSegment = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// A squared segmented control `settings-<name>` (UI-15): one segment per
/// `options` (id suffix and label) with `chosen` lit. `set` runs with the
/// one picked, by click, Enter or Space; the left and right arrows step to
/// its neighbour. A disabled one shows its value and takes no input.
#[allow(clippy::too_many_arguments, reason = "one drawing helper")]
pub fn segments(
    name: &str,
    options: &[(&'static str, Key)],
    focus: &[FocusHandle],
    chosen: usize,
    enabled: bool,
    set: SetSegment,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let count = options.len();
    let segments = options
        .iter()
        .zip(focus)
        .enumerate()
        .map(|(i, (&(suffix, label), focus))| {
            let on = i == chosen;
            let id = SharedString::from(format!("settings-{name}-{suffix}"));
            let sel = id.to_string();
            let (click, keys) = (Rc::clone(&set), Rc::clone(&set));
            div()
                .id(id)
                .debug_selector(move || sel.clone())
                .min_w(px(52.))
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(t.text.sm)
                .when(i > 0, |d| d.border_l_1().border_color(c.border))
                .map(|d| {
                    if on {
                        d.bg(c.accent).text_color(c.on_accent)
                    } else {
                        d.text_color(c.text_muted)
                    }
                })
                .when(!enabled, |d| d.opacity(0.5))
                .when(enabled, |d| {
                    d.track_focus(focus)
                        .cursor_pointer()
                        .when(!on, |d| d.hover(move |s| s.bg(c.bg_hover)))
                        .when(focus.is_focused(window), |d| {
                            d.border_1().border_color(c.focus_ring)
                        })
                        .on_click(move |_, window, cx| click(i, window, cx))
                        .on_key_down(move |ev, window, cx| {
                            let to = match ev.keystroke.key.as_str() {
                                "enter" | "space" => i,
                                "left" => (chosen + count - 1) % count,
                                "right" => (chosen + 1) % count,
                                _ => return,
                            };
                            keys(to, window, cx);
                            cx.stop_propagation();
                        })
                })
                .child(Text::new(label).resolve())
        });
    div()
        .flex()
        .overflow_hidden()
        .border_1()
        .border_color(c.border)
        .children(segments)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_finds_tabs_by_name_and_by_setting() {
        assert!(matches(SettingsTab::VoiceVideo, ""));
        assert!(matches(SettingsTab::VoiceVideo, "voice"));
        assert!(matches(SettingsTab::VoiceVideo, "Output DEVICE"));
        assert!(
            matches(SettingsTab::VoiceVideo, "headphones"),
            "a search word"
        );
        assert!(!matches(SettingsTab::About, "headphones"));
        assert!(matches(SettingsTab::About, "about"));
        assert!(matches(SettingsTab::Appearance, "theme"));
        assert!(matches(SettingsTab::Keybinds, "channel"));
    }

    #[test]
    fn built_tabs_keep_nav_order_and_the_first_is_built() {
        let order: Vec<usize> = BUILT
            .iter()
            .map(|t| SettingsTab::ALL.iter().position(|x| x == t).unwrap())
            .collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]));
        assert!(BUILT.contains(&FIRST));
    }

    #[test]
    fn every_registry_theme_has_a_tile() {
        let mut tiles: Vec<&str> = THEME_TILES.iter().map(|(v, _)| *v).collect();
        let mut themes = registry::THEMES.to_vec();
        tiles.sort_unstable();
        themes.sort_unstable();
        assert_eq!(tiles, themes);
    }
}
