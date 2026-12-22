//! The tabs that are built, what each page shows, and the shared section
//! and row look (UI-15: bordered panels with a caps heading strip; a row is
//! a label and an optional description left, the control right).

use gpui::{
    AnyElement, App, FontWeight, IntoElement, ParentElement as _, SharedString, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::settings::registry;
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::SettingsTab;

use crate::search::{found_in, marked, normalized};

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
    SettingsTab::MyUploads,
    SettingsTab::Appearance,
    SettingsTab::Accessibility,
    SettingsTab::VoiceVideo,
    SettingsTab::TextImages,
    SettingsTab::Notifications,
    SettingsTab::Keybinds,
    SettingsTab::Advanced,
    SettingsTab::Logs,
    SettingsTab::About,
];

/// The tab the user bar's settings button opens.
pub const FIRST: SettingsTab = SettingsTab::Account;

/// The Notifications page's switches: key and label. Sounds and taskbar
/// flash join once this client plays sounds and flashes (no dead UI).
pub const NOTIFICATION_SWITCHES: &[(&str, Key)] = &[
    (
        registry::DESKTOP_NOTIFICATIONS,
        Key::SettingsDesktopNotifications,
    ),
    (registry::UNREAD_BADGE, Key::SettingsUnreadBadge),
];

/// The number settings drawn as a slider.
pub const SLIDERS: &[&str] = &[registry::FONT_SIZE, registry::ZOOM, registry::SATURATION];

/// The settings a page shows, with their labels: the search matches them.
pub fn page_settings(tab: SettingsTab) -> &'static [(&'static str, Key)] {
    match tab {
        SettingsTab::Appearance => crate::appearance::SETTINGS,
        SettingsTab::Account => crate::account::SEARCH_LABELS,
        SettingsTab::MyUploads => crate::my_uploads::SEARCH_LABELS,
        SettingsTab::Accessibility => crate::accessibility::SETTINGS,
        SettingsTab::TextImages => crate::text_images::SETTINGS,
        SettingsTab::Notifications => NOTIFICATION_SWITCHES,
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
        SettingsTab::Logs => crate::diagnostics::SEARCH_LABELS,
        SettingsTab::Advanced => &[("", Key::StorageHeading), ("", Key::ClearImages)],
        _ => &[],
    }
}

/// The headings, notes and other fixed lines a page shows beside the labels
/// of [`page_settings`]: the search matches them too. What only shows in
/// some state is left out.
#[must_use]
pub fn page_texts(tab: SettingsTab) -> Vec<Key> {
    let texts: &[Key] = match tab {
        SettingsTab::Account => &[
            Key::AccountSecurityHeading,
            Key::AccountDeleteHeading,
            Key::AccountDeleteAbout,
        ],
        SettingsTab::PrivacySafety => &[
            Key::PrivacyAllowDmsDesc,
            Key::PrivacyRequestsDesc,
            Key::PrivacyBlockedDesc,
        ],
        SettingsTab::Appearance => &[
            Key::AppearancePreview,
            Key::AppearanceAccentDesc,
            Key::AppearanceTextSize,
            Key::AppearanceZoomDesc,
            Key::AppearanceDensityDesc,
        ],
        SettingsTab::Accessibility => &[
            Key::AccessMotion,
            Key::AccessReduceMotionDesc,
            Key::AccessReadability,
            Key::AccessHighContrastDesc,
            Key::AccessLargeFontDesc,
            Key::AccessTextSize,
            Key::AccessTextSizeDesc,
            Key::AccessUnderlineDesc,
            Key::AccessColours,
            Key::AccessSaturationDesc,
            Key::AccessChat,
            Key::AccessRoleColoursDesc,
        ],
        SettingsTab::VoiceVideo => &[Key::SettingsDevices, Key::SettingsDevicesNextCall],
        SettingsTab::TextImages => &[
            Key::ImagesMedia,
            Key::ImagesLinkPreviewDesc,
            Key::ImagesEmbedsDesc,
            Key::ImagesInlineDesc,
            Key::ImagesResetDesc,
        ],
        SettingsTab::Notifications => &[
            Key::SettingsNotificationsHeading,
            Key::SettingsDesktopNotificationsDesc,
            Key::SettingsUnreadBadgeDesc,
        ],
        SettingsTab::Keybinds => {
            return crate::keybinds::GROUPS
                .iter()
                .flat_map(|g| {
                    let rows = g.rows.iter().flat_map(|r| [Some(r.label), r.note]);
                    std::iter::once(g.title).chain(rows.flatten())
                })
                .collect();
        }
        SettingsTab::Advanced => &[Key::ClearImagesDesc],
        SettingsTab::Logs => &[
            Key::DiagIntro,
            Key::DiagLimits,
            Key::HelpTitle,
            Key::HelpNote,
            Key::EventLogDesc,
            Key::LogsTechnical,
        ],
        SettingsTab::About => &[
            Key::SettingsAboutApp,
            Key::SettingsAboutVersion,
            Key::SettingsAboutLicence,
        ],
        _ => &[],
    };
    texts.to_vec()
}

/// Whether `tab` matches the search `query`: its name, a text on its page,
/// or a search word of a setting there. An empty query matches all.
pub fn matches(tab: SettingsTab, query: &str) -> bool {
    let q = normalized(query);
    if q.is_empty() {
        return true;
    }
    let hit = |key: Key| found_in(&Text::new(key).resolve(), &q);
    hit(tab_label(tab))
        || page_settings(tab).iter().any(|(key, label)| {
            hit(*label)
                || registry::find(key).is_some_and(|d| d.keywords.iter().any(|w| found_in(w, &q)))
        })
        || page_texts(tab).into_iter().any(hit)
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
    section_with(title, None, rows, cx)
}

/// [`section`] with `aside` at the right end of its heading strip.
pub fn section_with(
    title: Key,
    aside: Option<AnyElement>,
    rows: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> AnyElement {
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
                .justify_between()
                .border_b_1()
                .border_color(c.border)
                .text_size(t.text.xxs)
                .font_weight(FontWeight::BOLD)
                .text_color(c.text_muted)
                .child(marked(Text::new(title).resolve().to_uppercase().into(), cx))
                .children(aside),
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

/// A row: label and optional description left, `control` right.
pub fn row(
    label: Key,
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
                        .child(marked(Text::new(label).resolve(), cx)),
                )
                .children(description.map(|d| {
                    div()
                        .mt(px(2.))
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(marked(d, cx))
                })),
        )
        .child(div().flex_none().child(control))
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
        assert!(matches(SettingsTab::Accessibility, "contrast"));
        assert!(matches(SettingsTab::Account, "banner"));
        assert!(matches(SettingsTab::Account, "two-factor"));
        assert!(matches(SettingsTab::MyUploads, "your files"));
        assert!(matches(SettingsTab::Keybinds, "message box"), "a note");
        assert!(matches(SettingsTab::About, "licence"));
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
